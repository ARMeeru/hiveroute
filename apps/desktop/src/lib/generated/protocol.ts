// AUTO-GENERATED from crates/protocol by `hive protocol export`. Do not edit.
// Wire protocol version: 1

export type AgentRunStatus = "queued" | "running" | "waiting_approval" | "verifying" | "done" | "failed" | "cancelled" | "paused" | "deferred";

export interface AlternativeDto {
  effort: Effort;
  estCostPct: number;
  model: string;
  provider: string;
  score: number;
  tier: Tier;
}

export type ApprovalDecision = "allow" | "deny" | "allow_for_session";

export type ApprovalKind = "command_execution" | "file_change" | "permissions";

export interface ApprovalScope {
  commandPattern?: string | null;
  durationSecs: number;
}

export interface AttachmentRef {
  id: string;
  mimeType: string;
  name: string;
  sha256: string;
  sizeBytes: number;
}

export type Capability = "swarm" | "router_explain" | "attachments" | "replay" | "stats" | "queue" | "mcp" | "hooks" | "terminal" | "tui";

export interface ClientHello {
  capabilities?: string[];
  clientName: string;
  protocolVersion: number;
}

export type ClientMessage = 
  | { attachments?: AttachmentRef[]; effort?: Effort | null; goal: string; mode?: RoutingMode | null; model?: string | null; project_id?: string | null; provider?: string | null; request_id: string; type: "submit_task"; urgent?: boolean }
  | { request_id: string; task_id: string; type: "cancel_task" }
  | { approval_id: string; decision: ApprovalDecision; request_id: string; scope?: ApprovalScope | null; type: "approval_decision" }
  | { goal: string; mode?: RoutingMode | null; project_id?: string | null; request_id: string; type: "plan_request" }
  | { request_id: string; type: "list_stats" }
  | { request_id: string; type: "ping" }
;

export type Effort = "low" | "medium" | "high";

export interface LimitWindowDto {
  durationMins: number;
  remainingPct: number;
  resetsAt?: string | null;
  usedPct: number;
}

export interface ProtocolErrorDto {
  code: string;
  message: string;
}

export type RiskLevel = "read" | "write" | "network" | "outside_project";

export interface RouterDecisionDto {
  alternatives: AlternativeDto[];
  confidence: number;
  effort: Effort;
  estExpectedPct: number;
  estHighPct: number;
  estLowPct: number;
  model: string;
  provider: string;
  reason: string;
  taskId: string;
  tier: Tier;
  trace: unknown;
  turnId: string;
}

export type RoutingMode = "cost" | "balanced" | "quality";

export type ServerEvent = 
  | { hello: ServerHello; type: "hello" }
  | { accepted: boolean; message: string; request_id: string; type: "ack" }
  | { current_action?: string | null; effort?: Effort | null; elapsed_ms: number; est_cost_pct: number; model?: string | null; progress: number; provider?: string | null; role: string; status: AgentRunStatus; task_id: string; thread_id?: string | null; tokens: number; type: "agent_status" }
  | { effort: Effort; model: string; provider: string; task_id: string; thread_id: string; tier: Tier; turn_id: string; type: "turn_started" }
  | { text: string; thread_id: string; turn_id: string; type: "turn_delta" }
  | { cost_pct: number; duration_ms: number; status: TurnStatus; summary?: string | null; thread_id: string; tokens: number; turn_id: string; type: "turn_completed" }
  | { approval_id: string; can_allow_for_session: boolean; details: string; diff?: string | null; expires_in_secs?: number | null; kind: ApprovalKind; risk: RiskLevel; summary: string; task_id: string; type: "approval_requested" }
  | { limits: LimitWindowDto[]; type: "limit_update" }
  | { decision: RouterDecisionDto; type: "router_decision" }
  | { critical_path: string[]; est_cost_high_pct: number; est_cost_low_pct: number; run_id: string; tasks: SwarmTaskDto[]; type: "swarm_plan" }
  | { code: string; message: string; recoverable: boolean; type: "error" }
  | { request_id: string; type: "pong" }
;

export interface ServerHello {
  acceptedCapabilities: Capability[];
  capabilities: Capability[];
  compatible: boolean;
  degraded: boolean;
  message: string;
  protocolVersion: number;
  serverVersion: string;
}

export interface SwarmTaskDto {
  claimedFiles: string[];
  deps: string[];
  estCostPct: number;
  id: string;
  model?: string | null;
  progress: number;
  provider?: string | null;
  role: string;
  status: string;
  title: string;
}

export type Tier = "micro" | "low" | "medium" | "high";

export type TurnStatus = "completed" | "failed" | "cancelled" | "limit_exhausted" | "rate_limited";

