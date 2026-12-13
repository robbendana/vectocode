//! Each page owns its document, history and form state. Only the foreground
//! page sends frames. The list is scoped to this managed Chromium process.
use super::*;

#[derive(Debug, Clone, Serialize)]
pub struct PageTab {
    pub id: String,
    #[serde(skip)]
    pub session: String,
    pub title: String,
    pub url: String,
}
#[derive(Default)]
pub(super) struct Pages {
    pub active: String,
    pub session: String,
    pub tabs: Vec<PageTab>,
}

fn stale() -> BrowserError {
    BrowserError::Invalid("The browser tabs changed. Refresh and try again.".into())
}
pub(super) async fn attach(h: &LiveBrowserHandle, initial: bool) -> BrowserResult<PageTab> {
    let existing = if initial {
        let list = send_cdp(h, "Target.getTargets", json!({})).await?;
        list["targetInfos"]
            .as_array()
            .and_then(|pages| {
                pages
                    .iter()
                    .find(|p| p["type"] == "page" && p["url"] == "about:blank")
            })
            .cloned()
    } else {
        None
    };
    let page = match existing {
        Some(p) => p,
        None => send_cdp(h, "Target.createTarget", json!({"url":"about:blank"})).await?,
    };
    let id = page["targetId"].as_str().ok_or_else(stale)?.to_string();
    let result = send_cdp(
        h,
        "Target.attachToTarget",
        json!({"targetId":id,"flatten":true}),
    )
    .await?;
    let tab = PageTab {
        id,
        session: result["sessionId"].as_str().ok_or_else(stale)?.to_string(),
        title: String::new(),
        url: "about:blank".into(),
    };
    let mut pages = h.pages.write().unwrap_or_else(|e| e.into_inner());
    pages.tabs.push(tab.clone());
    if initial {
        pages.active.clone_from(&tab.id);
        pages.session.clone_from(&tab.session);
    }
    Ok(tab)
}
impl LiveBrowserManager {
    pub async fn change_tab(
        &self,
        action: &str,
        id: &str,
        expected: &str,
    ) -> BrowserResult<LiveBrowserStatus> {
        let h = self.require_handle().await?;
        let _guard = h.switch.lock().await;
        let (active, tabs) = {
            let p = h.pages.read().unwrap_or_else(|e| e.into_inner());
            (p.active.clone(), p.tabs.clone())
        };
        if expected != active {
            return Err(stale());
        }
        let next = match action {
            "new" => attach(&h, false).await?,
            "select" => tabs
                .iter()
                .find(|t| t.id == id)
                .cloned()
                .ok_or_else(stale)?,
            "close" => {
                let pos = tabs.iter().position(|t| t.id == id).ok_or_else(stale)?;
                if tabs.len() == 1 {
                    self.stop().await;
                    return Ok(self.status().await);
                }
                let index = if id != active {
                    tabs.iter().position(|t| t.id == active).ok_or_else(stale)?
                } else if pos + 1 < tabs.len() {
                    pos + 1
                } else {
                    pos - 1
                };
                tabs[index].clone()
            }
            _ => return Err(stale()),
        };
        if next.id != active {
            send_cdp(&h, "Target.activateTarget", json!({"targetId":next.id})).await?;
            let _ = send_cdp(&h, "Page.stopScreencast", json!({})).await;
            let (width, height) = {
                let mut pages = h.pages.write().unwrap_or_else(|e| e.into_inner());
                let mut meta = h.meta.write().unwrap_or_else(|e| e.into_inner());
                if let Some(old) = pages.tabs.iter_mut().find(|t| t.id == active) {
                    old.url.clone_from(&meta.url);
                    old.title.clone_from(&meta.title);
                }
                pages.active = next.id;
                pages.session = next.session;
                meta.url = next.url;
                meta.title = next.title;
                h.last_refs
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clear();
                *h.last_frame.write().unwrap_or_else(|e| e.into_inner()) = None;
                (meta.width, meta.height)
            };
            for method in ["Page.enable", "DOM.enable", "Runtime.enable"] {
                send_cdp(&h, method, json!({})).await?;
            }
            ensure_page_focused(&h).await;
            refresh_meta_from_dom(&h, &self.events_tx).await;
            self.resize(width, height).await?;
        }
        if action == "close" {
            send_cdp(&h, "Target.closeTarget", json!({"targetId":id})).await?;
            h.pages
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .tabs
                .retain(|t| t.id != id);
        }
        Ok(self.status().await)
    }
}
