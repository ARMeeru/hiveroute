//! Image attachment import, validation, content-addressed dedup and retention cleanup.

use crate::config::AppConfig;
use crate::error::CoreError;
use crate::models::Artifact;
use crate::store::{index_artifact_fts, Store};
use hive_protocol::AttachmentRef;
use hive_providers::AttachmentInput;
use hive_security::{scan_text, SecretKind};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub const DEFAULT_MAX_ATTACHMENT_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageInfo {
    pub mime_type: String,
    pub extension: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub size_bytes: u64,
    pub sha256: String,
}

#[derive(Debug, Clone)]
pub struct AttachOptions {
    pub max_bytes: u64,
    pub expires_in_days: Option<i64>,
}

impl Default for AttachOptions {
    fn default() -> Self {
        Self {
            max_bytes: DEFAULT_MAX_ATTACHMENT_BYTES,
            expires_in_days: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct StoredAttachment {
    pub artifact: Artifact,
    pub attachment_ref: AttachmentRef,
    pub deduplicated: bool,
    pub secret_warning: Option<String>,
}

/// Parse image magic bytes and (where easy) dimensions. No external decoder is needed.
pub fn inspect_image(data: &[u8]) -> Result<ImageInfo, CoreError> {
    if data.is_empty() {
        return Err(CoreError::Invalid("empty image file".into()));
    }
    let (mime, ext, dims) =
        if data.len() >= 24 && data[..8] == [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A] {
            if &data[12..16] != b"IHDR" {
                return Err(CoreError::Invalid("PNG is missing IHDR header".into()));
            }
            let w = u32::from_be_bytes([data[16], data[17], data[18], data[19]]);
            let h = u32::from_be_bytes([data[20], data[21], data[22], data[23]]);
            ("image/png", "png", Some((w, h)))
        } else if data.len() >= 4 && data[0] == 0xFF && data[1] == 0xD8 {
            let dims = jpeg_dimensions(data);
            ("image/jpeg", "jpg", dims)
        } else if data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
            let dims = webp_dimensions(data);
            ("image/webp", "webp", dims)
        } else {
            return Err(CoreError::Invalid(
                "unsupported or invalid image: expected PNG, JPEG or WebP magic bytes".into(),
            ));
        };
    let mut hasher = Sha256::new();
    hasher.update(data);
    let sha256 = hex::encode(hasher.finalize());
    Ok(ImageInfo {
        mime_type: mime.into(),
        extension: ext.into(),
        width: dims.map(|d| d.0),
        height: dims.map(|d| d.1),
        size_bytes: data.len() as u64,
        sha256,
    })
}

fn jpeg_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2usize;
    while i + 9 < data.len() {
        if data[i] != 0xFF {
            i += 1;
            continue;
        }
        let marker = data[i + 1];
        if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            i += 2;
            continue;
        }
        if marker == 0xD9 || marker == 0xDA {
            break;
        }
        let len = u16::from_be_bytes([data[i + 2], data[i + 3]]) as usize;
        if len < 2 || i + 2 + len > data.len() {
            break;
        }
        if matches!(
            marker,
            0xC0 | 0xC1
                | 0xC2
                | 0xC3
                | 0xC5
                | 0xC6
                | 0xC7
                | 0xC9
                | 0xCA
                | 0xCB
                | 0xCD
                | 0xCE
                | 0xCF
        ) {
            let h = u16::from_be_bytes([data[i + 5], data[i + 6]]) as u32;
            let w = u16::from_be_bytes([data[i + 7], data[i + 8]]) as u32;
            return Some((w, h));
        }
        i += 2 + len;
    }
    None
}

fn webp_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() >= 30 && &data[12..16] == b"VP8X" {
        let w = 1 + u32::from_le_bytes([data[24], data[25], data[26], 0]);
        let h = 1 + u32::from_le_bytes([data[27], data[28], data[29], 0]);
        return Some((w, h));
    }
    None
}

fn secret_warning_for(data: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(data);
    let findings = scan_text(&text);
    let first = findings.first()?;
    let kind = match first.kind {
        SecretKind::OpenAiKey => "OpenAI key",
        SecretKind::AnthropicKey => "Anthropic key",
        SecretKind::GitHubToken => "GitHub token",
        SecretKind::AwsAccessKey => "AWS access key",
        SecretKind::SlackToken => "Slack token",
        SecretKind::Jwt => "JWT",
        SecretKind::PrivateKeyBlock => "private key",
        SecretKind::GenericApiKey => "API key/secret",
    };
    Some(format!(
        "possible secret detected in image data ({kind}); review before sending to a model"
    ))
}

fn attachment_ref_from(artifact: &Artifact) -> AttachmentRef {
    AttachmentRef {
        id: artifact.id.clone(),
        name: artifact.name.clone().unwrap_or_else(|| "image".into()),
        mime_type: artifact
            .mime_type
            .clone()
            .unwrap_or_else(|| "application/octet-stream".into()),
        sha256: artifact.sha256.clone().unwrap_or_default(),
        size_bytes: artifact.size_bytes.max(0) as u64,
    }
}

/// Validate and store an image attachment. Identical content is deduplicated by SHA-256.
pub fn store_attachment(
    store: &Store,
    config: &AppConfig,
    project_id: &str,
    task_id: Option<&str>,
    name: &str,
    data: &[u8],
    opts: &AttachOptions,
) -> Result<StoredAttachment, CoreError> {
    if data.len() as u64 > opts.max_bytes {
        return Err(CoreError::Invalid(format!(
            "image is {} bytes, exceeding the {} byte attachment limit (compress or crop it first)",
            data.len(),
            opts.max_bytes
        )));
    }
    let info = inspect_image(data)?;
    let warning = secret_warning_for(data);
    if let Some(existing) = store.find_artifact_by_sha(&info.sha256)? {
        if let Some(path) = &existing.path {
            if Path::new(path).is_file() {
                return Ok(StoredAttachment {
                    attachment_ref: attachment_ref_from(&existing),
                    artifact: existing,
                    deduplicated: true,
                    secret_warning: warning,
                });
            }
        }
    }
    let dir = config.attachments_dir(project_id);
    std::fs::create_dir_all(&dir)?;
    let file_path = dir.join(format!("{}.{}", info.sha256, info.extension));
    if !file_path.is_file() {
        let tmp = dir.join(format!(".{}.{}.tmp", info.sha256, std::process::id()));
        std::fs::write(&tmp, data)?;
        std::fs::rename(&tmp, &file_path)?;
    }
    let id = crate::new_id("art");
    let expires_at = opts
        .expires_in_days
        .map(|days| (chrono::Utc::now() + chrono::Duration::days(days)).to_rfc3339());
    let meta = serde_json::json!({
        "width": info.width,
        "height": info.height,
        "extension": info.extension,
        "deduplicated": false
    })
    .to_string();
    let artifact = store.insert_artifact(
        &id,
        Some(project_id),
        task_id,
        "image",
        Some(name),
        Some(&info.mime_type),
        Some(&info.sha256),
        Some(&file_path.to_string_lossy()),
        info.size_bytes as i64,
        info.width.map(i64::from),
        info.height.map(i64::from),
        Some(&meta),
        expires_at.as_deref(),
    )?;
    // Index artifact name/mime for history search.
    {
        let conn = store.db().lock();
        index_artifact_fts(
            &conn,
            &artifact.id,
            Some(project_id),
            &format!("{} {} image attachment", name, info.mime_type),
        )?;
    }
    Ok(StoredAttachment {
        attachment_ref: attachment_ref_from(&artifact),
        artifact,
        deduplicated: false,
        secret_warning: warning,
    })
}

/// Read an image file from disk and store it as a project attachment.
pub fn attach_image_file(
    store: &Store,
    config: &AppConfig,
    project_id: &str,
    task_id: Option<&str>,
    path: &std::path::Path,
    opts: &AttachOptions,
) -> Result<StoredAttachment, CoreError> {
    let data = std::fs::read(path)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "image".into());
    store_attachment(store, config, project_id, task_id, &name, &data, opts)
}

pub fn attachment_input_from_artifact(artifact: &Artifact) -> Result<AttachmentInput, CoreError> {
    let path = artifact
        .path
        .clone()
        .ok_or_else(|| CoreError::Invalid(format!("artifact {} has no file path", artifact.id)))?;
    let path = PathBuf::from(path);
    if !path.is_file() {
        return Err(CoreError::NotFound(format!(
            "attachment file {}",
            path.display()
        )));
    }
    Ok(AttachmentInput {
        local_path: path,
        mime_type: artifact
            .mime_type
            .clone()
            .unwrap_or_else(|| "application/octet-stream".into()),
    })
}

/// Remove expired artifact rows and files that are no longer referenced by any artifact row.
pub fn cleanup_expired_artifacts(store: &Store, now_iso: &str) -> Result<Vec<PathBuf>, CoreError> {
    let expired = store.purge_expired_artifacts(now_iso)?;
    let mut removed = Vec::new();
    for art in expired {
        let Some(path) = &art.path else { continue };
        let still_used = if let Some(sha) = &art.sha256 {
            store.find_artifact_by_sha(sha)?.is_some()
        } else {
            false
        };
        if !still_used {
            let p = PathBuf::from(path);
            if p.is_file() {
                std::fs::remove_file(&p)?;
            }
            removed.push(p);
        }
    }
    Ok(removed)
}

/// Delete attachment files for a project (used after DB rows are wiped).
pub fn wipe_project_files(config: &AppConfig, project_id: &str) -> Result<(), CoreError> {
    let dir = config.projects_dir().join(project_id);
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    Ok(())
}
