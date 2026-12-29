//! Local-only history, spending and token aggregation for AgentQuotaBar.
//! All filesystem roots are explicit. Call refresh_local on a background thread.
mod calendar;
mod model;
mod store;
pub use calendar::{month, today, RETENTION_DAYS};
pub use model::{
    current_accounts, identity, local_account_id, period_rank, primary_metric, remaining_number,
    reset_text, token_text, wallet_owner,
};
mod history;
pub use history::{load_history, record, record_costs, record_only, spending};
mod cost;
pub use cost::{cost_summary, database_daily, database_path, invalidate_costs};
mod local;
mod scanner;
pub use local::{load_local, local_key, refresh_local, refresh_local_keyed};
mod display;
pub use display::{
    format_money, history_cost, history_days, history_stats, history_values, into_history_days,
    weekly_lower_bound,
};

#[cfg(test)]
mod tests;
