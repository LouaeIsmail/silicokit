import type { AssertionStatus } from "./primitives.js";

export type Operand =
  | { kind: "metric_ref"; ref: string }
  | { kind: "baseline_ref"; ref: string }
  | { kind: "constant"; value: number };

export type SetOperand =
  | { kind: "metric_set_ref"; ref: string }
  | { kind: "baseline_set_ref"; ref: string }
  | { kind: "constant_set"; items: string[] };

export type JsonPrimitive = string | number | boolean | null;

export type CriterionNode =
  | {
      op: "gt" | "gte" | "lt" | "lte" | "eq" | "neq";
      left: Operand;
      right: Operand;
      tol?: number;
    }
  | {
      op: "between";
      value: Operand;
      min: number;
      max: number;
      inclusive_min: boolean;
      inclusive_max: boolean;
    }
  | {
      op: "is_finite";
      value: Operand;
    }
  | {
      op: "difference_gte" | "difference_lte" | "ratio_gte" | "ratio_lte";
      left: Operand;
      right: Operand;
      threshold: number;
    }
  | {
      op: "abs_diff_lte";
      left: Operand;
      right: Operand;
      tolerance: number;
    }
  | {
      op: "set_overlap_gte" | "jaccard_gte";
      left: SetOperand;
      right: SetOperand;
      threshold: number;
    }
  | {
      op: "all" | "any";
      children: CriterionNode[];
    }
  | {
      op: "not";
      child: CriterionNode;
    }
  | {
      op: "registered_evaluator";
      evaluator_id: string;
      params: Record<string, JsonPrimitive>;
    };

export interface AstValidationIssue {
  path: string;
  message: string;
}

export interface AstValidationResult {
  valid: boolean;
  issues: AstValidationIssue[];
}

const MAX_AST_DEPTH = 16;
const MAX_CHILDREN = 64;
const EVALUATOR_ID_PATTERN = /^[a-z0-9][a-z0-9_.-]{1,64}$/;
const FORBIDDEN_KEYS = new Set(["eval", "code", "expr", "expression", "script", "__proto__", "constructor", "prototype"]);

function isPlainObject(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

function validateOperand(operand: unknown, path: string, issues: AstValidationIssue[]): void {
  if (!isPlainObject(operand)) {
    issues.push({ path, message: "Operand must be an object." });
    return;
  }
  for (const key of Object.keys(operand)) {
    if (FORBIDDEN_KEYS.has(key)) {
      issues.push({ path: `${path}.${key}`, message: `Forbidden key '${key}' in assertion AST.` });
    }
  }
  const kind = operand["kind"];
  if (kind === "metric_ref" || kind === "baseline_ref") {
    const ref = operand["ref"];
    if (typeof ref !== "string" || ref.trim().length === 0) {
      issues.push({ path: `${path}.ref`, message: "Reference operand must have a non-empty string ref." });
    }
    if (Object.keys(operand).some((k) => k !== "kind" && k !== "ref")) {
      issues.push({ path, message: "Unexpected extra fields on reference operand." });
    }
  } else if (kind === "constant") {
    const value = operand["value"];
    if (typeof value !== "number" || !Number.isFinite(value)) {
      issues.push({ path: `${path}.value`, message: "Constant operand must be a finite number." });
    }
    if (Object.keys(operand).some((k) => k !== "kind" && k !== "value")) {
      issues.push({ path, message: "Unexpected extra fields on constant operand." });
    }
  } else {
    issues.push({ path: `${path}.kind`, message: `Unsupported operand kind: ${String(kind)}` });
  }
}

function validateSetOperand(operand: unknown, path: string, issues: AstValidationIssue[]): void {
  if (!isPlainObject(operand)) {
    issues.push({ path, message: "SetOperand must be an object." });
    return;
  }
  const kind = operand["kind"];
  if (kind === "metric_set_ref" || kind === "baseline_set_ref") {
    const ref = operand["ref"];
    if (typeof ref !== "string" || ref.trim().length === 0) {
      issues.push({ path: `${path}.ref`, message: "Set reference operand must have a non-empty string ref." });
    }
  } else if (kind === "constant_set") {
    const items = operand["items"];
    if (!Array.isArray(items) || !items.every((x) => typeof x === "string")) {
      issues.push({ path: `${path}.items`, message: "constant_set items must be an array of strings." });
    }
  } else {
    issues.push({ path: `${path}.kind`, message: `Unsupported set operand kind: ${String(kind)}` });
  }
}

function validateNodeRecursive(node: unknown, path: string, depth: number, issues: AstValidationIssue[]): void {
  if (depth > MAX_AST_DEPTH) {
    issues.push({ path, message: `Assertion AST exceeds max nesting depth of ${MAX_AST_DEPTH}.` });
    return;
  }
  if (!isPlainObject(node)) {
    issues.push({ path, message: "CriterionNode must be an object." });
    return;
  }
  for (const key of Object.keys(node)) {
    if (FORBIDDEN_KEYS.has(key)) {
      issues.push({ path: `${path}.${key}`, message: `Arbitrary code/expression key '${key}' is forbidden in assertion AST.` });
    }
  }

  const op = node["op"];
  switch (op) {
    case "gt":
    case "gte":
    case "lt":
    case "lte":
    case "eq":
    case "neq": {
      validateOperand(node["left"], `${path}.left`, issues);
      validateOperand(node["right"], `${path}.right`, issues);
      if (node["tol"] !== undefined) {
        const tol = node["tol"];
        if (typeof tol !== "number" || !Number.isFinite(tol) || tol < 0) {
          issues.push({ path: `${path}.tol`, message: "tol must be a finite non-negative number." });
        }
      }
      break;
    }
    case "between": {
      validateOperand(node["value"], `${path}.value`, issues);
      const min = node["min"];
      const max = node["max"];
      if (typeof min !== "number" || !Number.isFinite(min)) {
        issues.push({ path: `${path}.min`, message: "between.min must be a finite number." });
      }
      if (typeof max !== "number" || !Number.isFinite(max)) {
        issues.push({ path: `${path}.max`, message: "between.max must be a finite number." });
      }
      if (typeof min === "number" && typeof max === "number" && min > max) {
        issues.push({ path, message: "between.min must be <= between.max." });
      }
      if (typeof node["inclusive_min"] !== "boolean" || typeof node["inclusive_max"] !== "boolean") {
        issues.push({ path, message: "between.inclusive_min and inclusive_max must be booleans." });
      }
      break;
    }
    case "is_finite": {
      validateOperand(node["value"], `${path}.value`, issues);
      break;
    }
    case "difference_gte":
    case "difference_lte":
    case "ratio_gte":
    case "ratio_lte": {
      validateOperand(node["left"], `${path}.left`, issues);
      validateOperand(node["right"], `${path}.right`, issues);
      const threshold = node["threshold"];
      if (typeof threshold !== "number" || !Number.isFinite(threshold)) {
        issues.push({ path: `${path}.threshold`, message: "threshold must be a finite number." });
      }
      break;
    }
    case "abs_diff_lte": {
      validateOperand(node["left"], `${path}.left`, issues);
      validateOperand(node["right"], `${path}.right`, issues);
      const tolerance = node["tolerance"];
      if (typeof tolerance !== "number" || !Number.isFinite(tolerance) || tolerance < 0) {
        issues.push({ path: `${path}.tolerance`, message: "tolerance must be a finite non-negative number." });
      }
      break;
    }
    case "set_overlap_gte":
    case "jaccard_gte": {
      validateSetOperand(node["left"], `${path}.left`, issues);
      validateSetOperand(node["right"], `${path}.right`, issues);
      const threshold = node["threshold"];
      if (typeof threshold !== "number" || !Number.isFinite(threshold) || threshold < 0 || threshold > 1) {
        issues.push({ path: `${path}.threshold`, message: "Set overlap/Jaccard threshold must be in [0, 1]." });
      }
      break;
    }
    case "all":
    case "any": {
      const children = node["children"];
      if (!Array.isArray(children) || children.length === 0 || children.length > MAX_CHILDREN) {
        issues.push({ path: `${path}.children`, message: `${op} requires between 1 and ${MAX_CHILDREN} child nodes.` });
      } else {
        children.forEach((child, idx) => validateNodeRecursive(child, `${path}.children[${idx}]`, depth + 1, issues));
      }
      break;
    }
    case "not": {
      validateNodeRecursive(node["child"], `${path}.child`, depth + 1, issues);
      break;
    }
    case "registered_evaluator": {
      const id = node["evaluator_id"];
      if (typeof id !== "string" || !EVALUATOR_ID_PATTERN.test(id)) {
        issues.push({ path: `${path}.evaluator_id`, message: "evaluator_id must match ^[a-z0-9][a-z0-9_.-]{1,64}$." });
      }
      const params = node["params"];
      if (!isPlainObject(params)) {
        issues.push({ path: `${path}.params`, message: "registered_evaluator.params must be an object of JSON primitives." });
      } else {
        for (const [k, v] of Object.entries(params)) {
          const ok = v === null || typeof v === "string" || typeof v === "boolean" || (typeof v === "number" && Number.isFinite(v));
          if (!ok) {
            issues.push({ path: `${path}.params.${k}`, message: "registered_evaluator params must be finite JSON primitives." });
          }
        }
      }
      break;
    }
    default:
      issues.push({ path: `${path}.op`, message: `Unsupported assertion operator: ${String(op)}` });
  }
}

export function validateCriterionAst(node: unknown): AstValidationResult {
  const issues: AstValidationIssue[] = [];
  validateNodeRecursive(node, "$", 0, issues);
  return { valid: issues.length === 0, issues };
}

export interface MetricSample {
  value: number | null;
  split_id?: string | null;
  denominator_n?: number;
}

export interface AssertionEvalContext {
  metrics: Record<string, MetricSample>;
  baselines?: Record<string, MetricSample>;
  metricSets?: Record<string, string[]>;
  baselineSets?: Record<string, string[]>;
  requiredSplitId?: string | null;
  minDenominatorN?: number | null;
}

export interface CriterionEvalOutcome {
  status: Extract<AssertionStatus, "criterion-met" | "criterion-not-met" | "inconclusive" | "error">;
  caveats: string[];
  computed_delta?: number | null;
}

const NON_PROOF_CAVEAT =
  "Computational criterion evaluated within declared split and tolerance; not statistical proof or biological validation.";

function resolveNumeric(
  operand: Operand,
  ctx: AssertionEvalContext,
  caveats: string[],
): { ok: true; value: number } | { ok: false; reason: string } {
  if (operand.kind === "constant") {
    if (!Number.isFinite(operand.value)) {
      return { ok: false, reason: "Constant operand is non-finite." };
    }
    return { ok: true, value: operand.value };
  }
  const source = operand.kind === "metric_ref" ? ctx.metrics : (ctx.baselines ?? {});
  const sample = source[operand.ref];
  if (!sample) {
    return { ok: false, reason: `Missing ${operand.kind} '${operand.ref}'.` };
  }
  if (ctx.requiredSplitId && sample.split_id && sample.split_id !== ctx.requiredSplitId) {
    return {
      ok: false,
      reason: `Scope mismatch for '${operand.ref}': expected split '${ctx.requiredSplitId}', found '${sample.split_id}'.`,
    };
  }
  if (ctx.minDenominatorN && sample.denominator_n !== undefined && sample.denominator_n < ctx.minDenominatorN) {
    return {
      ok: false,
      reason: `Insufficient denominator for '${operand.ref}': ${sample.denominator_n} < ${ctx.minDenominatorN}.`,
    };
  }
  if (sample.value === null || !Number.isFinite(sample.value)) {
    caveats.push(`Non-finite or missing numeric value for '${operand.ref}'.`);
    return { ok: false, reason: `Non-finite or missing value for '${operand.ref}'.` };
  }
  return { ok: true, value: sample.value };
}

function resolveSet(operand: SetOperand, ctx: AssertionEvalContext): Set<string> | null {
  if (operand.kind === "constant_set") {
    return new Set(operand.items);
  }
  const map = operand.kind === "metric_set_ref" ? (ctx.metricSets ?? {}) : (ctx.baselineSets ?? {});
  const arr = map[operand.ref];
  return arr ? new Set(arr) : null;
}

export function evaluateCriterionAst(
  node: CriterionNode,
  ctx: AssertionEvalContext,
): CriterionEvalOutcome {
  const validation = validateCriterionAst(node);
  if (!validation.valid) {
    return {
      status: "error",
      caveats: validation.issues.map((i) => `${i.path}: ${i.message}`),
    };
  }
  const caveats: string[] = [NON_PROOF_CAVEAT];
  const res = evalNode(node, ctx, caveats);
  return { ...res, caveats };
}

function evalNode(
  node: CriterionNode,
  ctx: AssertionEvalContext,
  caveats: string[],
): { status: CriterionEvalOutcome["status"]; computed_delta?: number | null } {
  switch (node.op) {
    case "is_finite": {
      const val = resolveNumeric(node.value, ctx, caveats);
      return { status: val.ok ? "criterion-met" : "criterion-not-met" };
    }
    case "gt":
    case "gte":
    case "lt":
    case "lte":
    case "eq":
    case "neq": {
      const l = resolveNumeric(node.left, ctx, caveats);
      const r = resolveNumeric(node.right, ctx, caveats);
      if (!l.ok || !r.ok) {
        if (!l.ok) caveats.push(l.reason);
        if (!r.ok) caveats.push(r.reason);
        return { status: "inconclusive" };
      }
      const tol = node.tol ?? 0;
      const diff = l.value - r.value;
      let passed = false;
      if (node.op === "gt") passed = l.value > r.value;
      if (node.op === "gte") passed = l.value >= r.value - tol;
      if (node.op === "lt") passed = l.value < r.value;
      if (node.op === "lte") passed = l.value <= r.value + tol;
      if (node.op === "eq") passed = Math.abs(diff) <= tol;
      if (node.op === "neq") passed = Math.abs(diff) > tol;
      return { status: passed ? "criterion-met" : "criterion-not-met", computed_delta: diff };
    }
    case "between": {
      const v = resolveNumeric(node.value, ctx, caveats);
      if (!v.ok) {
        caveats.push(v.reason);
        return { status: "inconclusive" };
      }
      const loOk = node.inclusive_min ? v.value >= node.min : v.value > node.min;
      const hiOk = node.inclusive_max ? v.value <= node.max : v.value < node.max;
      return { status: loOk && hiOk ? "criterion-met" : "criterion-not-met" };
    }
    case "difference_gte":
    case "difference_lte": {
      const l = resolveNumeric(node.left, ctx, caveats);
      const r = resolveNumeric(node.right, ctx, caveats);
      if (!l.ok || !r.ok) {
        if (!l.ok) caveats.push(l.reason);
        if (!r.ok) caveats.push(r.reason);
        return { status: "inconclusive" };
      }
      const diff = l.value - r.value;
      const passed = node.op === "difference_gte" ? diff >= node.threshold : diff <= node.threshold;
      return { status: passed ? "criterion-met" : "criterion-not-met", computed_delta: diff };
    }
    case "ratio_gte":
    case "ratio_lte": {
      const l = resolveNumeric(node.left, ctx, caveats);
      const r = resolveNumeric(node.right, ctx, caveats);
      if (!l.ok || !r.ok) {
        if (!l.ok) caveats.push(l.reason);
        if (!r.ok) caveats.push(r.reason);
        return { status: "inconclusive" };
      }
      if (r.value === 0) {
        caveats.push("Zero denominator in ratio criterion.");
        return { status: "inconclusive" };
      }
      const ratio = l.value / r.value;
      const passed = node.op === "ratio_gte" ? ratio >= node.threshold : ratio <= node.threshold;
      return { status: passed ? "criterion-met" : "criterion-not-met", computed_delta: ratio };
    }
    case "abs_diff_lte": {
      const l = resolveNumeric(node.left, ctx, caveats);
      const r = resolveNumeric(node.right, ctx, caveats);
      if (!l.ok || !r.ok) {
        if (!l.ok) caveats.push(l.reason);
        if (!r.ok) caveats.push(r.reason);
        return { status: "inconclusive" };
      }
      const absDiff = Math.abs(l.value - r.value);
      return { status: absDiff <= node.tolerance ? "criterion-met" : "criterion-not-met", computed_delta: absDiff };
    }
    case "set_overlap_gte":
    case "jaccard_gte": {
      const ls = resolveSet(node.left, ctx);
      const rs = resolveSet(node.right, ctx);
      if (!ls || !rs) {
        caveats.push("Missing set operand for overlap/Jaccard criterion.");
        return { status: "inconclusive" };
      }
      if (ls.size === 0 || rs.size === 0) {
        caveats.push("Empty set operand yields undefined overlap/Jaccard.");
        return { status: "inconclusive" };
      }
      let inter = 0;
      for (const item of ls) {
        if (rs.has(item)) inter += 1;
      }
      const denom = node.op === "set_overlap_gte" ? Math.min(ls.size, rs.size) : ls.size + rs.size - inter;
      const score = inter / denom;
      return { status: score >= node.threshold ? "criterion-met" : "criterion-not-met", computed_delta: score };
    }
    case "all": {
      let hasInconclusive = false;
      for (const child of node.children) {
        const c = evalNode(child, ctx, caveats);
        if (c.status === "error") return { status: "error" };
        if (c.status === "criterion-not-met") return { status: "criterion-not-met" };
        if (c.status === "inconclusive") hasInconclusive = true;
      }
      return { status: hasInconclusive ? "inconclusive" : "criterion-met" };
    }
    case "any": {
      let hasInconclusive = false;
      for (const child of node.children) {
        const c = evalNode(child, ctx, caveats);
        if (c.status === "error") return { status: "error" };
        if (c.status === "criterion-met") return { status: "criterion-met" };
        if (c.status === "inconclusive") hasInconclusive = true;
      }
      return { status: hasInconclusive ? "inconclusive" : "criterion-not-met" };
    }
    case "not": {
      const c = evalNode(node.child, ctx, caveats);
      if (c.status === "criterion-met") return { status: "criterion-not-met" };
      if (c.status === "criterion-not-met") return { status: "criterion-met" };
      return { status: c.status };
    }
    case "registered_evaluator": {
      caveats.push(`Registered Python evaluator '${node.evaluator_id}' requires trusted worker execution.`);
      return { status: "inconclusive" };
    }
  }
}
