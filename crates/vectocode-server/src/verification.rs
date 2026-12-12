use super::{ApiError, ApiResult, AppState, Arc, Json, Router, State, UrlPath, get};
use vectocode_core::verification::{self, Action};

pub(super) fn router() -> Router<Arc<AppState>> {
    Router::new().route("/api/runs/{id}/verification", get(inspect).post(decide))
}

async fn read(state: Arc<AppState>, id: String) -> ApiResult {
    tokio::task::spawn_blocking(move || verification::reports(&state.db, &id))
        .await
        .map_err(|_| ApiError::internal("Could not check this version."))?
        .map(Json)
        .map_err(|e| ApiError::not_found("verification_unavailable", e))
}

async fn inspect(State(state): State<Arc<AppState>>, UrlPath(id): UrlPath<String>) -> ApiResult {
    read(state, id).await
}

async fn decide(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(action): Json<Action>,
) -> ApiResult {
    verification::decide(
        &state.db,
        &state.settings,
        &state.vault.masker(),
        &state.limiter,
        &id,
        action,
    )
    .await
    .map_err(|e| ApiError::conflict("verification_unavailable", e))?;
    read(state, id).await
}
