//! Schema and TypeScript binding generation from the Rust protocol types.

use crate::*;
use schemars::{schema_for, JsonSchema};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// Bundle used only to teach `schemars` all root types so every definition is emitted.
#[derive(JsonSchema)]
#[allow(dead_code)]
struct ProtocolSchemaBundle {
    client_hello: ClientHello,
    server_hello: ServerHello,
    client_message: ClientMessage,
    server_event: ServerEvent,
    approval_decision: ApprovalDecision,
    approval_scope: ApprovalScope,
    capability: Capability,
    routing_mode: RoutingMode,
    tier: Tier,
    effort: Effort,
    attachment_ref: AttachmentRef,
    limit_window: LimitWindowDto,
    router_decision: RouterDecisionDto,
    alternative: AlternativeDto,
    swarm_task: SwarmTaskDto,
    agent_run_status: AgentRunStatus,
    turn_status: TurnStatus,
    approval_kind: ApprovalKind,
    risk_level: RiskLevel,
    protocol_error: ProtocolErrorDto,
}

/// JSON-friendly mirror of `ProtocolError` for schema completeness.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolErrorDto {
    pub code: String,
    pub message: String,
}

/// Deterministic JSON Schema for the whole protocol.
pub fn protocol_schema_json() -> Value {
    let root = schema_for!(ProtocolSchemaBundle);
    serde_json::to_value(root).expect("protocol schema serializes")
}

fn definitions(schema: &Value) -> Map<String, Value> {
    schema
        .get("definitions")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn ref_name(schema: &Value) -> Option<String> {
    schema
        .get("$ref")
        .and_then(Value::as_str)
        .and_then(|r| r.strip_prefix("#/definitions/"))
        .map(str::to_string)
}

fn const_string(schema: &Value) -> Option<String> {
    if let Some(s) = schema.get("const").and_then(Value::as_str) {
        return Some(s.to_string());
    }
    if let Some(arr) = schema.get("enum").and_then(Value::as_array) {
        if arr.len() == 1 {
            return arr[0].as_str().map(str::to_string);
        }
    }
    None
}

fn is_null_schema(schema: &Value) -> bool {
    schema.get("type").and_then(Value::as_str) == Some("null")
}

fn ts_type(schema: &Value) -> String {
    if let Some(name) = ref_name(schema) {
        return name;
    }
    if let Some(c) = const_string(schema) {
        return format!("{:?}", c);
    }
    if let Some(arr) = schema.get("enum").and_then(Value::as_array) {
        let parts: Vec<String> = arr
            .iter()
            .map(|v| match v {
                Value::String(s) => format!("{s:?}"),
                other => other.to_string(),
            })
            .collect();
        return parts.join(" | ");
    }
    if let Some(variants) = schema.get("oneOf").and_then(Value::as_array) {
        let mut parts: Vec<String> = Vec::new();
        for v in variants {
            let t = ts_type(v);
            if !parts.contains(&t) {
                parts.push(t);
            }
        }
        return parts.join(" | ");
    }
    if let Some(variants) = schema.get("anyOf").and_then(Value::as_array) {
        let mut parts: Vec<String> = Vec::new();
        for v in variants {
            let t = ts_type(v);
            if !parts.contains(&t) {
                parts.push(t);
            }
        }
        return parts.join(" | ");
    }
    match schema.get("type") {
        Some(Value::String(t)) => {
            let ty: String = match t.as_str() {
                "string" => "string".to_string(),
                "integer" | "number" => "number".to_string(),
                "boolean" => "boolean".to_string(),
                "null" => "null".to_string(),
                "array" => {
                    let inner = schema
                        .get("items")
                        .map(ts_type)
                        .unwrap_or_else(|| "unknown".into());
                    if inner.contains(" | ") {
                        format!("({inner})[]")
                    } else {
                        format!("{inner}[]")
                    }
                }
                "object" => {
                    if let Some(props) = schema.get("properties").and_then(Value::as_object) {
                        object_literal(schema, props)
                    } else if let Some(additional) = schema.get("additionalProperties") {
                        if additional.is_boolean() {
                            "Record<string, unknown>".to_string()
                        } else {
                            format!("Record<string, {}>", ts_type(additional))
                        }
                    } else {
                        "Record<string, unknown>".to_string()
                    }
                }
                _ => "unknown".to_string(),
            };
            ty
        }
        Some(Value::Array(types)) => types
            .iter()
            .filter_map(Value::as_str)
            .map(|t| -> String {
                match t {
                    "string" => "string".to_string(),
                    "integer" | "number" => "number".to_string(),
                    "boolean" => "boolean".to_string(),
                    "null" => "null".to_string(),
                    "array" => "unknown[]".to_string(),
                    "object" => "Record<string, unknown>".to_string(),
                    _ => "unknown".to_string(),
                }
            })
            .collect::<Vec<String>>()
            .join(" | "),
        _ => "unknown".into(),
    }
}

fn object_literal(schema: &Value, props: &Map<String, Value>) -> String {
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut fields = Vec::new();
    for (name, prop) in props {
        let optional = if required.contains(&name.as_str()) {
            ""
        } else {
            "?"
        };
        fields.push(format!("{name}{optional}: {}", ts_type(prop)));
    }
    if fields.is_empty() {
        "Record<string, unknown>".into()
    } else {
        format!("{{ {} }}", fields.join("; "))
    }
}

/// Generate TypeScript bindings from the JSON Schema definitions.
pub fn typescript_bindings() -> String {
    let schema = protocol_schema_json();
    let defs = definitions(&schema);
    let mut names: BTreeMap<String, Value> = BTreeMap::new();
    for (name, def) in defs {
        if name == "ProtocolSchemaBundle" {
            continue;
        }
        names.insert(name, def);
    }
    let mut out = String::new();
    out.push_str(
        "// AUTO-GENERATED from crates/protocol by `hive protocol export`. Do not edit.\n",
    );
    out.push_str(&format!("// Wire protocol version: {PROTOCOL_VERSION}\n\n"));
    for (name, def) in &names {
        out.push_str(&format!("export type {name} = "));
        if let Some(variants) = def.get("oneOf").and_then(Value::as_array) {
            let non_null: Vec<&Value> = variants.iter().filter(|v| !is_null_schema(v)).collect();
            let is_tagged_union = non_null.len() > 1
                && non_null.iter().all(|v| {
                    v.get("properties")
                        .and_then(|p| p.get("type"))
                        .and_then(const_string)
                        .is_some()
                });
            if is_tagged_union {
                out.push('\n');
                for v in non_null {
                    let lit = ts_type(v);
                    out.push_str(&format!("  | {lit}\n"));
                }
                out.push_str(";\n\n");
            } else {
                out.push_str(&ts_type(def));
                out.push_str(";\n\n");
            }
        } else if def.get("type").and_then(Value::as_str) == Some("object")
            && def.get("properties").is_some()
        {
            // Plain struct -> interface.
            out.clear_after_last_generated(name);
            let props = def.get("properties").and_then(Value::as_object).unwrap();
            let required: Vec<&str> = def
                .get("required")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let mut iface = format!("export interface {name} {{\n");
            for (pname, prop) in props {
                let opt = if required.contains(&pname.as_str()) {
                    ""
                } else {
                    "?"
                };
                iface.push_str(&format!("  {pname}{opt}: {};\n", ts_type(prop)));
            }
            iface.push_str("}\n\n");
            out.push_str(&iface);
        } else {
            out.push_str(&ts_type(def));
            out.push_str(";\n\n");
        }
    }
    out
}

trait ClearAfterGenerated {
    fn clear_after_last_generated(&mut self, name: &str);
}

impl ClearAfterGenerated for String {
    fn clear_after_last_generated(&mut self, name: &str) {
        let marker = format!("export type {name} = ");
        if let Some(pos) = self.rfind(&marker) {
            self.truncate(pos);
        }
    }
}
