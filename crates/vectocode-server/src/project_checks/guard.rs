//! Optional additional policy for the desktop's built-in MCP surface only.
use super::*;
use vectocode_core::{db::DbResult, vectocheck::gate};

fn enabled(db: &Db) -> DbResult<bool> {
    db.with(|c| {
        Ok(
            c.query_row("SELECT enabled FROM desktop_guard WHERE id=1", [], |r| {
                r.get(0)
            })
            .optional()?
            .unwrap_or(false),
        )
    })
}
fn record(db: &Db, tool: &str, decision: &str) -> DbResult<()> {
    db.with(|c|{
        let tx=c.unchecked_transaction()?;
        tx.execute("INSERT INTO desktop_guard_log(at,tool,decision) VALUES (?1,?2,?3)",rusqlite::params![now_ms(),tool,decision])?;
        tx.execute("DELETE FROM desktop_guard_log WHERE id NOT IN (SELECT id FROM desktop_guard_log ORDER BY id DESC LIMIT 30)",[])?;
        tx.commit()?;
        Ok(())
    })
}
fn unavailable() -> ApiError {
    ApiError::conflict(
        "desktop_guard",
        "The tool policy is unavailable. Check desktop access.",
    )
}
pub(crate) async fn show(State(state): State<Arc<AppState>>) -> ApiResult {
    let log=state.db.with(|c|{
        let mut q=c.prepare("SELECT at,tool,decision FROM desktop_guard_log ORDER BY id DESC LIMIT 30")?;
        let rows=q.query_map([],|r|Ok(json!({"at":r.get::<_,i64>(0)?,"tool":r.get::<_,String>(1)?,"decision":r.get::<_,String>(2)?})))?;
        Ok(rows.collect::<Result<Vec<_>,_>>()?)
    }).map_err(|_|unavailable())?;
    Ok(Json(
        json!({"enabled":enabled(&state.db).map_err(|_|unavailable())?,"desktop":state.computer_consent.get().is_some(),
        "preview":[gate("browser_snapshot"),gate("browser_click"),gate("browser_vault_login")],"log":log}),
    ))
}

pub(crate) async fn confirm(state: &AppState, detail: String) -> bool {
    let Some(prompt) = state.computer_consent.get() else {
        return false;
    };
    let Ok(_exclusive) = state.computer_prompt.try_lock() else {
        return false;
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    prompt(detail, tx);
    matches!(
        tokio::time::timeout(std::time::Duration::from_secs(45), rx).await,
        Ok(Ok(true))
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Switch {
    enabled: bool,
}

pub(crate) async fn configure(
    State(state): State<Arc<AppState>>,
    Json(input): Json<Switch>,
) -> ApiResult {
    let action = if input.enabled { "Turn on" } else { "Turn off" };
    if !confirm(&state,format!("{action} VectoCheck for built-in browser and computer tools across this desktop profile? This setting stays in effect until changed. Existing permissions still apply.")).await{
        return Err(unavailable());
    }
    state
        .db
        .with(|c| {
            c.execute(
                "INSERT OR REPLACE INTO desktop_guard(id,enabled) VALUES (1,?1)",
                [input.enabled],
            )?;
            Ok(())
        })
        .map_err(|_| unavailable())?;
    show(State(state)).await
}

pub(crate) async fn permits(state: &AppState, tool: &str, arguments: &Value) -> bool {
    match enabled(&state.db) {
        Ok(false) => return true,
        Err(_) => return false,
        Ok(true) => {}
    }
    let verdict = gate(tool);
    let label = if verdict == "block" && tool != "browser_vault_login" {
        "unknown"
    } else {
        tool
    };
    if record(&state.db, label, verdict).is_err() {
        return false;
    }
    match verdict {
        "allow" => true,
        // These already require an exact-action native prompt immediately below this gate.
        "ask" if tool.starts_with("computer_") => true,
        "ask" => {
            let mut args = arguments.clone();
            if let Some(object) = args.as_object_mut() {
                for key in ["approved", "shieldMode", "shield_mode"] {
                    object.remove(key);
                }
            }
            let detail = state.vault.masker().mask(&format!(
                "VectoCheck · {}\n{}",
                tool.replace('_', " "),
                args
            ));
            detail.chars().count() <= 500 && confirm(state, detail).await
        }
        _ => false,
    }
}
