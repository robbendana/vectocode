use super::{
    ApiError, ApiResult, AppState, Arc, DefaultBodyLimit, HeaderMap, HeaderValue, Json, Response,
    Router, State, UrlPath, build_stream_response, get, header, json, post,
};
use vectocode_core::review::board;
pub(super) fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/review/assets",
            post(save).layer(DefaultBodyLimit::max(33 * 1024 * 1024)),
        )
        .route("/api/artifacts/{id}/versions", get(versions))
        .route(
            "/api/artifacts/{id}/versions/{version}/pages/{page}",
            get(page),
        )
        .route(
            "/api/artifacts/{id}/versions/{version}/media/{page}",
            get(media),
        )
}
async fn save(State(state): State<Arc<AppState>>, Json(input): Json<board::Save>) -> ApiResult {
    let app = state.clone();
    let result =
        tokio::task::spawn_blocking(move || board::save(&app.db, input, &app.vault.masker()))
            .await
            .map_err(|_| ApiError::internal("Could not prepare this review copy."))??;
    state.broadcast(
        json!({"type":"artifact.updated","artifactId":result["artifact"]["id"],"status":"pending"}),
    );
    Ok(Json(result))
}
async fn versions(State(state): State<Arc<AppState>>, UrlPath(id): UrlPath<String>) -> ApiResult {
    Ok(Json(board::versions(&state.db, &id)?))
}
async fn page(
    State(state): State<Arc<AppState>>,
    UrlPath((id, version, number)): UrlPath<(String, i64, i64)>,
) -> ApiResult {
    let result = tokio::task::spawn_blocking(move || {
        board::page(&state.db, &id, version, number, &state.vault.masker())
    })
    .await
    .map_err(|_| ApiError::internal("Could not load this review page."))??;
    Ok(Json(result))
}
async fn media(
    State(state): State<Arc<AppState>>,
    UrlPath((id, version, number)): UrlPath<(String, i64, i64)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let (mime, bytes) = board::media(&state.db, &id, version, number)?;
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let mut response = build_stream_response(&mime, bytes.len() as u64, range, |start, count| {
        Ok(bytes[start as usize..(start + count) as usize].to_vec())
    })?;
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    Ok(response)
}
