import { Plus, Trash2 } from "lucide-react";
import type { SmartField, SmartOperator, SmartRule, SmartRuleGroup, SmartSort } from "@prism/api-client";
import { Button, Input } from "@prism/ui";

const FIELDS: { id: SmartField; label: string; type: "text" | "number" | "bool" }[] = [
  { id: "title", label: "Title", type: "text" },
  { id: "artist", label: "Artist", type: "text" },
  { id: "album", label: "Album", type: "text" },
  { id: "genre", label: "Genre", type: "text" },
  { id: "kind", label: "Kind", type: "text" },
  { id: "year", label: "Year", type: "number" },
  { id: "added_days_ago", label: "Added (days ago)", type: "number" },
  { id: "last_played_days_ago", label: "Last played (days ago)", type: "number" },
  { id: "play_count", label: "Play count", type: "number" },
  { id: "rating", label: "My rating", type: "number" },
  { id: "duration_ms", label: "Duration (ms)", type: "number" },
  { id: "favorite", label: "Favorite", type: "bool" },
];

const OPS: Record<"text" | "number" | "bool", { id: SmartOperator; label: string }[]> = {
  text: [
    { id: "is", label: "is" },
    { id: "is_not", label: "is not" },
    { id: "contains", label: "contains" },
    { id: "not_contains", label: "does not contain" },
    { id: "starts_with", label: "starts with" },
  ],
  number: [
    { id: "is", label: "=" },
    { id: "is_not", label: "≠" },
    { id: "gt", label: ">" },
    { id: "gte", label: "≥" },
    { id: "lt", label: "<" },
    { id: "lte", label: "≤" },
    { id: "between", label: "between" },
  ],
  bool: [
    { id: "is", label: "is" },
    { id: "is_not", label: "is not" },
  ],
};

export const SORTS: { id: SmartSort; label: string }[] = [
  { id: "title_asc", label: "Title A–Z" },
  { id: "artist_asc", label: "Artist A–Z" },
  { id: "year_desc", label: "Newest year" },
  { id: "year_asc", label: "Oldest year" },
  { id: "added_desc", label: "Recently added" },
  { id: "play_count_desc", label: "Most played" },
  { id: "last_played_desc", label: "Recently played" },
  { id: "rating_desc", label: "Highest rated" },
  { id: "duration_asc", label: "Shortest" },
  { id: "random", label: "Random" },
];

function fieldType(field: SmartField) {
  return FIELDS.find((f) => f.id === field)?.type ?? "text";
}

function defaultRule(field: SmartField): SmartRule {
  const t = fieldType(field);
  if (t === "bool") return { field, operator: "is", value: true };
  if (t === "number") return { field, operator: "gte", value: 0 };
  return { field, operator: "contains", value: "" };
}

interface SmartRuleBuilderProps {
  value: SmartRuleGroup;
  onChange: (next: SmartRuleGroup) => void;
}

/** Flat AND/OR rule editor (nested groups are supported by the API; the UI edits one level). */
export function SmartRuleBuilder({ value, onChange }: SmartRuleBuilderProps) {
  const rules = value.rules ?? [];
  const setRule = (i: number, rule: SmartRule) =>
    onChange({ ...value, rules: rules.map((r, j) => (j === i ? rule : r)) });

  return (
    <div className="space-y-2" data-testid="smart-rule-builder">
      <div className="flex items-center gap-2 text-sm">
        Match
        <select
          className="rounded-md border border-zinc-700 bg-zinc-900 px-2 py-1 text-xs"
          value={value.match_mode ?? "all"}
          onChange={(e) => onChange({ ...value, match_mode: e.target.value as "all" | "any" })}
          data-testid="smart-match-mode"
        >
          <option value="all">all</option>
          <option value="any">any</option>
        </select>
        of these rules
      </div>
      {rules.map((rule, i) => {
        const t = fieldType(rule.field);
        const range =
          typeof rule.value === "object" && rule.value !== null ? (rule.value as { min: number; max: number }) : null;
        return (
          <div key={i} className="flex flex-wrap items-center gap-2">
            <select
              className="rounded-md border border-zinc-700 bg-zinc-900 px-2 py-1 text-xs"
              value={rule.field}
              onChange={(e) => setRule(i, defaultRule(e.target.value as SmartField))}
              data-testid={`smart-rule-field-${i}`}
            >
              {FIELDS.map((f) => (
                <option key={f.id} value={f.id}>
                  {f.label}
                </option>
              ))}
            </select>
            <select
              className="rounded-md border border-zinc-700 bg-zinc-900 px-2 py-1 text-xs"
              value={rule.operator}
              onChange={(e) => {
                const operator = e.target.value as SmartOperator;
                const num = typeof rule.value === "number" ? rule.value : range?.min ?? 0;
                const v = operator === "between" ? { min: num, max: num } : t === "number" ? num : rule.value;
                setRule(i, { ...rule, operator, value: v });
              }}
              data-testid={`smart-rule-op-${i}`}
            >
              {OPS[t].map((o) => (
                <option key={o.id} value={o.id}>
                  {o.label}
                </option>
              ))}
            </select>
            {t === "bool" ? (
              <select
                className="rounded-md border border-zinc-700 bg-zinc-900 px-2 py-1 text-xs"
                value={String(rule.value)}
                onChange={(e) => setRule(i, { ...rule, value: e.target.value === "true" })}
                data-testid={`smart-rule-value-${i}`}
              >
                <option value="true">true</option>
                <option value="false">false</option>
              </select>
            ) : rule.operator === "between" && range ? (
              <>
                <Input
                  type="number"
                  className="h-8 w-24"
                  value={range.min}
                  onChange={(e) => setRule(i, { ...rule, value: { ...range, min: Number(e.target.value) } })}
                  data-testid={`smart-rule-value-${i}`}
                />
                <span className="text-xs">and</span>
                <Input
                  type="number"
                  className="h-8 w-24"
                  value={range.max}
                  onChange={(e) => setRule(i, { ...rule, value: { ...range, max: Number(e.target.value) } })}
                  data-testid={`smart-rule-value2-${i}`}
                />
              </>
            ) : (
              <Input
                type={t === "number" ? "number" : "text"}
                className="h-8 w-44"
                value={String(rule.value)}
                onChange={(e) =>
                  setRule(i, { ...rule, value: t === "number" ? Number(e.target.value) : e.target.value })
                }
                data-testid={`smart-rule-value-${i}`}
              />
            )}
            <Button type="button"
              size="icon"
              variant="ghost"
              className="h-8 w-8"
              onClick={() => onChange({ ...value, rules: rules.filter((_, j) => j !== i) })}
              data-testid={`remove-smart-rule-${i}`}
            >
              <Trash2 className="h-4 w-4" />
            </Button>
          </div>
        );
      })}
      <Button type="button"
        size="sm"
        variant="outline"
        onClick={() => onChange({ ...value, rules: [...rules, defaultRule("genre")] })}
        data-testid="add-smart-rule-btn"
      >
        <Plus className="h-4 w-4" /> Add rule
      </Button>
    </div>
  );
}
