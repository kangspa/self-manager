/**
 * The chosen filter values (option ids) that still exist.
 *
 * Filter choices are remembered and synced, so a choice can point at an
 * option that was deleted since (or is not synced to this device yet). Such a
 * choice must filter nothing: otherwise rows disappear while the filter
 * button reads "전체".
 *
 * Used by: features/ledger/Expenses, features/goals/Goals, features/home/widgets.
 */
export function liveIds(chosen: number[], options: { id: number }[]): number[] {
  return chosen.filter((id) => options.some((o) => o.id === id));
}

/**
 * The id of the first option still in use (not archived), or null: the
 * starting 상태 of a new row. An archived option is hidden from the pickers, so
 * a new row must not start on it.
 * Used by: features/ledger (Expenses "+ 지출 추가", Subscriptions, notifRule),
 * features/goals/Goals (new goal).
 */
export function firstLive(options: { id: number; archived?: number | null }[]): number | null {
  return options.find((o) => !o.archived)?.id ?? null;
}
