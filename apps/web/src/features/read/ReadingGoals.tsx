import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Target, Trash2 } from "lucide-react";
import type { GoalMetric, GoalPeriod } from "@prism/api-client";
import { Button, Card, Dialog, Field, IconButton, Input, Select } from "@prism/ui";
import { queryKeys, runAction, useReadingGoals } from "../../lib/queries";
import { prismClient } from "../../lib/store";

const METRIC_LABEL: Record<GoalMetric, string> = { books: "books", pages: "pages", minutes: "minutes" };
const PERIOD_LABEL: Record<GoalPeriod, string> = { day: "today", week: "this week", month: "this month", year: "this year" };

function useRefreshGoals() {
  const qc = useQueryClient();
  return () => void qc.invalidateQueries({ queryKey: queryKeys.readingGoals() });
}

/** Goals with their progress from real reading sessions. A summary surface, so it's a Card. */
export function ReadingGoalsCard() {
  const goals = useReadingGoals().data;
  const refresh = useRefreshGoals();
  return (
    <Card className="space-y-3 p-4" data-testid="reading-goals">
      <h2 className="flex items-center gap-2 text-sm font-semibold">
        <Target className="h-4 w-4 text-tint-300" /> Reading goals
      </h2>
      {goals?.map((g) => {
        const pct = Math.min(100, Math.round((g.current / g.target) * 100));
        return (
          <div key={g.id} className="space-y-1" data-testid={`goal-${g.metric}-${g.period}`} data-current={g.current} data-target={g.target}>
            <div className="flex items-center gap-2 text-xs">
              <span className="flex-1">
                {g.current} / {g.target} {METRIC_LABEL[g.metric]} {PERIOD_LABEL[g.period]}
              </span>
              <IconButton
                icon={Trash2}
                label="Delete goal"
                size="sm"
                className="-my-1.5 h-7 w-7 text-muted-foreground hover:text-destructive"
                onClick={() => void runAction(() => prismClient.deleteReadingGoal(g.id), { onSuccess: refresh })}
                data-testid={`goal-delete-${g.metric}-${g.period}`}
              />
            </div>
            <div className="h-1.5 overflow-hidden rounded-full bg-border">
              <div className="h-full rounded-full bg-primary" style={{ width: `${pct}%` }} />
            </div>
          </div>
        );
      })}
      {goals?.length === 0 && <p className="text-xs text-muted-foreground">No goals yet.</p>}
    </Card>
  );
}

/** Set a goal; one goal per metric and period, so saving an existing pair updates its target. */
export function AddGoalDialog({ onClose }: { onClose: () => void }) {
  const [metric, setMetric] = useState<GoalMetric>("books");
  const [period, setPeriod] = useState<GoalPeriod>("year");
  const [target, setTarget] = useState(12);
  const [error, setError] = useState<string | null>(null);
  const refresh = useRefreshGoals();
  return (
    <Dialog
      open
      onClose={onClose}
      title="Reading goal"
      onSubmit={() =>
        void runAction(() => prismClient.upsertReadingGoal({ metric, period, target }), {
          setError,
          onSuccess: () => {
            refresh();
            onClose();
          },
        })
      }
      error={error}
      footer={
        <Button size="sm" type="submit" data-testid="goal-save-btn">
          Save goal
        </Button>
      }
    >
      <div className="grid grid-cols-3 gap-3">
        <Field label="Target">
          <Input
            type="number"
            min={1}
            value={target}
            onChange={(e) => setTarget(Math.max(1, Number(e.target.value) || 1))}
            data-testid="goal-target"
          />
        </Field>
        <Field label="Of">
          <Select value={metric} onChange={(e) => setMetric(e.target.value as GoalMetric)} data-testid="goal-metric">
            <option value="books">books</option>
            <option value="pages">pages</option>
            <option value="minutes">minutes</option>
          </Select>
        </Field>
        <Field label="Per">
          <Select value={period} onChange={(e) => setPeriod(e.target.value as GoalPeriod)} data-testid="goal-period">
            <option value="day">day</option>
            <option value="week">week</option>
            <option value="month">month</option>
            <option value="year">year</option>
          </Select>
        </Field>
      </div>
    </Dialog>
  );
}
