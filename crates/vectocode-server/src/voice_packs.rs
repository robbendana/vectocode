//! Explicit desktop-only management of the built-in speech engines.
use super::*;
use vectocode_core::voice::packs;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PackRequest {
    pack: String,
    action: String,
}

fn desktop_request(headers: &HeaderMap) -> bool {
    let Some(host) = headers.get(header::HOST).and_then(|h| h.to_str().ok()) else {
        return false;
    };
    let Ok(authority) = host.parse::<axum::http::uri::Authority>() else {
        return false;
    };
    if !matches!(authority.host(), "127.0.0.1" | "[::1]" | "localhost")
        || host.contains('@')
        || headers.contains_key("forwarded")
        || headers.contains_key("x-forwarded-host")
        || headers.contains_key("x-forwarded-for")
    {
        return false;
    }
    headers.get(header::ORIGIN).is_none_or(|origin| {
        origin
            .to_str()
            .ok()
            .is_some_and(|origin| origin == format!("http://{host}"))
    }) && headers
        .get("sec-fetch-site")
        .is_none_or(|site| site == "same-origin" || site == "none")
}

pub(super) async fn status(State(state): State<Arc<AppState>>) -> ApiResult {
    let mut result = packs::status(&state.db.data_dir);
    let fresh=state.db.with(|c|Ok(c.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM voice_config) AND NOT EXISTS(SELECT 1 FROM threads)",[],|r|r.get::<_,bool>(0))?)).unwrap_or(false);
    result["needsSetup"] = json!(fresh);
    Ok(Json(result))
}

pub(super) async fn manage(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(request): Json<PackRequest>,
) -> ApiResult {
    if !desktop_request(&headers) {
        return Err(ApiError::forbidden(
            "voice_pack_local_only",
            "Manage voice packs from this desktop.",
        ));
    }
    packs::manage(&state.db.data_dir, &request.pack, &request.action)
        .await
        .map(Json)
        .map_err(|reason| ApiError::bad_request("voice_pack", reason))
}

pub(super) async fn prepare(State(state): State<Arc<AppState>>, headers: HeaderMap) -> ApiResult {
    let cfg = state.voice.load_config(&state.db);
    if !desktop_request(&headers) || !cfg.built_in() || state.voice.desktop_call_active() {
        return Err(ApiError::forbidden(
            "voice_pack_local_only",
            "Select an installed local voice first.",
        ));
    }
    packs::prepare(&state.db.data_dir, &cfg.local_tts_engine)
        .await
        .map_err(|e| ApiError::service_unavailable("local_speaker", e))?;
    Ok(Json(json!({"ready":true})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn management_requires_the_desktop_origin() {
        let mut h = HeaderMap::new();
        assert!(!desktop_request(&h));
        h.insert(header::HOST, HeaderValue::from_static("127.0.0.1:18852"));
        h.insert(
            header::ORIGIN,
            HeaderValue::from_static("http://127.0.0.1:18852"),
        );
        assert!(desktop_request(&h));
        h.insert(
            header::ORIGIN,
            HeaderValue::from_static("http://localhost:8880"),
        );
        assert!(!desktop_request(&h));
        h.remove(header::ORIGIN);
        h.insert(header::HOST, HeaderValue::from_static("notlocalhost:8080"));
        assert!(!desktop_request(&h));
    }
}
