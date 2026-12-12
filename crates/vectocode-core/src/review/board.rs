//! Review copies stay local. A revision never rewrites its source file, message,
//! earlier pages or already delivered feedback.
use super::*;

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Anchor {
    pub page: Option<u32>,
    pub paragraph: Option<u32>,
    pub start_ms: Option<u64>,
    pub end_ms: Option<u64>,
    pub duration_ms: Option<u64>,
    /// Proportions of the actual rendered asset, excluding letterbox padding.
    pub region: Option<[f64; 4]>,
}

impl Anchor {
    pub(super) fn validate(
        &self,
        c: &rusqlite::Connection,
        id: &str,
        version: i64,
    ) -> ReviewResult<()> {
        let (kind, count): (String, i64) = c.query_row(
            "SELECT kind,COALESCE((SELECT total FROM review_sources WHERE artifact_id=?1 AND version=?2),(SELECT COUNT(*) FROM review_pages WHERE artifact_id=?1 AND version=?2))
             FROM artifacts WHERE id=?1 AND version=?2",
            params![id, version],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let paged = matches!(kind.as_str(), "pages" | "slides");
        if self
            .page
            .is_some_and(|p| !paged || p == 0 || i64::from(p) > count)
            || self.paragraph.is_some_and(|n| n == 0 || n > 1_000_000)
        {
            return Err(ReviewError::Invalid(
                "Check the page, slide or paragraph number.".into(),
            ));
        }
        if let Some([x, y, w, h]) = self.region
            && (!matches!(
                kind.as_str(),
                "image" | "picture" | "html" | "pages" | "slides" | "video"
            ) || (paged && self.page.is_none())
                || ![x, y, w, h].iter().all(|n| n.is_finite() && *n >= 0.0)
                || w <= 0.0
                || h <= 0.0
                || x + w > 100.001
                || y + h > 100.001)
        {
            return Err(ReviewError::Invalid(
                "Select a region inside this image or frame.".into(),
            ));
        }
        if self.start_ms.is_some() || self.end_ms.is_some() || self.duration_ms.is_some() {
            let (Some(start), Some(duration)) = (self.start_ms, self.duration_ms) else {
                return Err(ReviewError::Invalid(
                    "Load the recording before setting a timestamp.".into(),
                ));
            };
            if !matches!(kind.as_str(), "audio" | "video")
                || duration == 0
                || duration > 604_800_000
                || start > duration
                || self
                    .end_ms
                    .is_some_and(|end| end <= start || end > duration)
            {
                return Err(ReviewError::Invalid(
                    "Use an increasing time range within the recording.".into(),
                ));
            }
        }
        Ok(())
    }
    pub(super) fn label(&self, kind: &str) -> String {
        let mut parts = Vec::new();
        if let Some(p) = self.page {
            parts.push(format!(
                "{} {p}",
                if kind == "slides" { "slide" } else { "page" }
            ));
        }
        if let Some(p) = self.paragraph {
            parts.push(format!("paragraph {p}"));
        }
        if let Some(ms) = self.start_ms {
            let time = |value: u64| {
                format!(
                    "{}:{:02}.{:03}",
                    value / 60000,
                    (value / 1000) % 60,
                    value % 1000
                )
            };
            let mut text = time(ms);
            if let Some(end) = self.end_ms {
                text.push_str(&format!("–{}", time(end)));
            }
            parts.push(text);
        }
        if let Some([x, y, w, h]) = self.region {
            if kind == "html" {
                parts.push("1280 × 720 preview".to_string());
            }
            parts.push(format!(
                "region x {x:.2}% y {y:.2}% width {w:.2}% height {h:.2}%"
            ));
        }
        parts.join(", ")
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Save {
    pub project_id: String,
    pub thread_id: String,
    pub worktree: String,
    pub artifact_id: Option<String>,
    pub expected_version: Option<i64>,
    pub expected_status: Option<String>,
    pub title: String,
    pub kind: String,
    pub content: Option<String>,
    pub source_message_id: Option<String>,
    pub file_name: Option<String>,
    pub data_url: Option<String>,
}

struct Media {
    mime: String,
    bytes: Vec<u8>,
    text: String,
}
fn invalid(text: &str) -> ReviewError {
    ReviewError::Invalid(text.to_owned())
}
const LIMIT: usize = 24 * 1024 * 1024;
struct Document {
    name: String,
    bytes: Vec<u8>,
    total: usize,
}
fn decode_media(
    input: &Save,
    masker: &SecretMasker,
) -> ReviewResult<(Vec<Media>, Option<Document>)> {
    let Some(raw) = &input.data_url else {
        return Ok((Vec::new(), None));
    };
    let (prefix, data) = raw
        .split_once(",")
        .ok_or_else(|| invalid("Choose a local file."))?;
    let mime = prefix
        .strip_prefix("data:")
        .and_then(|s| s.strip_suffix(";base64"))
        .ok_or_else(|| invalid("Choose a local image, document, video or audio file."))?;
    if data.len() > LIMIT / 3 * 4 {
        return Err(invalid("This file exceeds the 24 MiB review limit."));
    }
    let bytes = B64
        .decode(data)
        .map_err(|_| invalid("Could not read the selected file."))?;
    if bytes.is_empty() || bytes.len() > LIMIT {
        return Err(invalid("Choose a nonempty file up to 24 MiB."));
    }
    if matches!(input.kind.as_str(), "pages" | "slides") {
        let name = input.file_name.as_deref().unwrap_or("");
        if name.contains(['/', '\\']) || name.len() > 240 {
            return Err(invalid("Choose one local file."));
        }
        let parts =
            super::pages::convert_range(name, &bytes, 1, 1).map_err(ReviewError::Invalid)?;
        if parts.pages.is_empty() {
            return Err(invalid("The document did not produce a page."));
        }
        let source = Document {
            name: name.to_owned(),
            bytes,
            total: parts.total,
        };
        let first = parts
            .pages
            .into_iter()
            .map(|p| Media {
                mime: "image/png".into(),
                bytes: p.png,
                text: masker.mask(&p.text),
            })
            .collect();
        return Ok((first, Some(source)));
    }
    let valid = match input.kind.as_str() {
        "picture" => matches!(
            mime,
            "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/avif"
        ),
        "audio" => matches!(
            mime,
            "audio/wav"
                | "audio/x-wav"
                | "audio/mpeg"
                | "audio/mp4"
                | "audio/ogg"
                | "audio/webm"
                | "audio/flac"
                | "audio/x-m4a"
        ),
        "video" => matches!(mime, "video/mp4" | "video/webm" | "video/ogg"),
        _ => false,
    };
    if !valid {
        return Err(invalid(
            "Unsupported format. Export an image, MP4, WebM or audio clip.",
        ));
    }
    Ok((
        vec![Media {
            mime: mime.to_owned(),
            bytes,
            text: String::new(),
        }],
        None,
    ))
}

pub fn save(db: &Db, input: Save, masker: &SecretMasker) -> ReviewResult<Value> {
    save_inner(db, input, masker, None)
}
fn save_inner(
    db: &Db,
    input: Save,
    masker: &SecretMasker,
    voice: Option<&RevisionInput>,
) -> ReviewResult<Value> {
    let pid = normalize_project_id(Some(&input.project_id));
    let tid = input.thread_id.trim();
    let version = input.expected_version.unwrap_or(0);
    let title = masker.mask(input.title.trim());
    if title.is_empty() || title.chars().count() > 180 || title.chars().any(char::is_control) {
        return Err(invalid("Give this copy a short title."));
    }
    if input.worktree.trim().is_empty()
        || input.artifact_id.is_some() != (version > 0)
        || version > i64::MAX - 2
    {
        return Err(stale_version());
    }
    let id = input
        .artifact_id
        .clone()
        .unwrap_or_else(|| format!("art_{}", uuid::Uuid::new_v4().simple()));
    if usize::from(input.content.is_some())
        + usize::from(input.source_message_id.is_some())
        + usize::from(input.data_url.is_some())
        != 1
    {
        return Err(invalid("Choose exactly one source for this revision."));
    }
    // Recheck after decoding too. Conversion can outlive a project switch.
    let verify = |c: &rusqlite::Connection| -> ReviewResult<()> {
        let (project, copy) = thread_scope(c, tid)?;
        if project != pid || copy != input.worktree {
            return Err(wrong_owner());
        }
        if version > 0 {
            comment_scope(c, &pid, tid, Some(&copy), Some(&id), version)?;
            let (status, url): (String, String) = c.query_row(
                "SELECT status,preview_url FROM artifacts WHERE id=?1",
                [&id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if Some(status.as_str()) != input.expected_status.as_deref() {
                return Err(stale_version());
            }
            if !url.is_empty() {
                return Err(invalid(
                    "Capture the running page before saving a new version.",
                ));
            }
        }
        Ok(())
    };
    db.with(|c| Ok(verify(c)))??;
    let (pages, doc) = decode_media(&input, masker)?;
    review_transaction(db, |c| {
        verify(c)?;
        if let Some(q) = voice {
            visual_target(c, q, masker)?;
            let n = c.execute(
                "UPDATE review_voice_requests SET active=0 WHERE request_id=?1 AND signature=?2
                    AND active=1 AND created_at>=?3",
                params![q.request_id, fingerprint(q), now_ms() - 300_000],
            )?;
            if n != 1 {
                return Err(ReviewError::Conflict(
                    "The selected version or live request changed. Check the latest mockup.".into(),
                ));
            }
        }
        let (source, content) = if pages.is_empty() {
            if !matches!(input.kind.as_str(), "text" | "markdown" | "code" | "html") {
                return Err(invalid("Choose text, Markdown, code or static HTML."));
            }
            let (source, text) = if let Some(mid) = &input.source_message_id {
                let body=c.query_row("SELECT content FROM messages WHERE id=?1 AND thread_id=?2 AND role='assistant'",
                       params![mid,tid],|r|r.get::<_,String>(0)).optional()?.ok_or_else(wrong_owner)?;
                ("agent", body)
            } else {
                (
                    if voice.is_some() { "voice" } else { "edit" },
                    input.content.clone().unwrap_or_default(),
                )
            };
            if text.trim().is_empty() || text.len() > 1024 * 1024 {
                return Err(invalid("Use nonempty text up to 1 MiB."));
            }
            (source, masker.mask(&text))
        } else {
            ("import", String::new())
        };
        let now = now_ms();
        let next = version + 1;
        if version > 0 {
            // Snapshot the legacy original once. Subsequent revisions have immutable copies.
            c.execute("INSERT OR IGNORE INTO review_versions(artifact_id,version,title,kind,source,content,worktree,created_at)
                SELECT id,version,title,kind,'original',content,?1,created_at FROM artifacts WHERE id=?2",params![input.worktree,id])?;
            let n=c.execute("UPDATE artifacts SET title=?1,kind=?2,content=?3,version=?4,status='pending',thread_id=?5,updated_at=?6,path=''
                WHERE id=?7 AND version=?8 AND status=?9",params![title,input.kind,content,next,tid,now,id,version,input.expected_status])?;
            if n != 1 {
                return Err(stale_version());
            }
        } else {
            c.execute("INSERT INTO artifacts(id,project_id,thread_id,title,kind,content,status,version,created_at,updated_at)
               VALUES(?1,?2,?3,?4,?5,?6,'pending',1,?7,?7)",params![id,pid,tid,title,input.kind,content,now])?;
        }
        c.execute("INSERT INTO review_versions(artifact_id,version,title,kind,source,content,worktree,created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",params![id,next,title,input.kind,source,content,input.worktree,now])?;
        if let Some(doc) = doc {
            c.execute("INSERT INTO review_sources(artifact_id,version,file_name,bytes,total) VALUES(?1,?2,?3,?4,?5)",
                       params![id,next,doc.name,doc.bytes,doc.total as i64])?;
        }
        for (i, page) in pages.iter().enumerate() {
            c.execute(
                "INSERT INTO review_pages(artifact_id,version,page,mime,bytes,extracted_text)
             VALUES(?1,?2,?3,?4,?5,?6)",
                params![id, next, (i + 1) as i64, page.mime, page.bytes, page.text],
            )?;
        }
        Ok(
            json!({"artifact":{"id":id,"projectId":pid,"threadId":tid,"title":title,"kind":input.kind,
            "content":content,"status":"pending","reviewCopy":true,"version":next,"createdAt":ts_to_iso(now),"worktree":input.worktree}}),
        )
    })
}

pub fn versions(db: &Db, id: &str) -> ReviewResult<Value> {
    let list=db.with(|c|{
        let mut stmt=c.prepare("SELECT v.version,v.title,v.kind,v.source,v.created_at,v.worktree,
             COALESCE((SELECT total FROM review_sources s WHERE s.artifact_id=v.artifact_id AND s.version=v.version), (SELECT COUNT(*) FROM review_pages p WHERE p.artifact_id=v.artifact_id AND p.version=v.version))
             FROM review_versions v WHERE v.artifact_id=?1 ORDER BY v.version DESC")?;
        let versions=stmt.query_map([id],|r|Ok(json!({"version":r.get::<_,i64>(0)?,"title":r.get::<_,String>(1)?,
            "kind":r.get::<_,String>(2)?,"source":r.get::<_,String>(3)?,"createdAt":ts_to_iso(r.get(4)?),
            "worktree":r.get::<_,String>(5)?,"pageCount":r.get::<_,i64>(6)?})))?.collect::<Result<Vec<_>,_>>()?;
        let mut audit=c.prepare("SELECT version,decision,note,created_at FROM review_decisions WHERE artifact_id=?1 ORDER BY created_at DESC LIMIT 100")?;
        let decisions=audit.query_map([id],|r|Ok(json!({"version":r.get::<_,Option<i64>>(0)?,"decision":r.get::<_,String>(1)?,
             "note":r.get::<_,String>(2)?,"createdAt":ts_to_iso(r.get(3)?)})))?.collect::<Result<Vec<_>,_>>()?;
        Ok(json!({"versions":versions,"decisions":decisions}))
    })?;
    Ok(list)
}

// Convert only the requested page, outside the DB lock. Never serve original
// Office bytes. Eight replaceable renderings bound the size of each local cache.
pub fn page(
    db: &Db,
    id: &str,
    version: i64,
    page: i64,
    masker: &SecretMasker,
) -> ReviewResult<Value> {
    if page < 1 {
        return Err(invalid("Page numbers start at 1."));
    }
    let source=db.with(|c|Ok(c.query_row(
        "SELECT file_name,bytes,total FROM review_sources WHERE artifact_id=?1 AND version=?2 AND total>=?3
            AND NOT EXISTS (SELECT 1 FROM review_pages WHERE artifact_id=?1 AND version=?2 AND page=?3)",params![id,version,page],
            |r|Ok((r.get::<_,String>(0)?,r.get::<_,Vec<u8>>(1)?,r.get::<_,i64>(2)?))).optional()?))?;
    if let Some((name, bytes, total)) = source {
        let window = super::pages::convert_range(&name, &bytes, page as usize, 1)
            .map_err(ReviewError::Invalid)?;
        if window.total as i64 != total || window.first as i64 != page {
            return Err(stale_version());
        }
        let part = window.pages.into_iter().next().ok_or_else(stale_version)?;
        let text = masker.mask(&part.text);
        review_transaction(db, |c| {
            c.execute("INSERT OR IGNORE INTO review_pages(artifact_id,version,page,mime,bytes,extracted_text)
                VALUES(?1,?2,?3,'image/png',?4,?5)",params![id,version,page,part.png,text])?;
            c.execute("DELETE FROM review_pages WHERE artifact_id=?1 AND version=?2 AND page<>?3 AND rowid NOT IN
                (SELECT rowid FROM review_pages WHERE artifact_id=?1 AND version=?2 ORDER BY rowid DESC LIMIT 8)",params![id,version,page])?;
            Ok(())
        })?;
    }
    db.with(|c|{
        Ok(c.query_row("SELECT v.title,v.kind,v.content,p.extracted_text,p.mime FROM review_versions v
             LEFT JOIN review_pages p ON p.artifact_id=v.artifact_id AND p.version=v.version AND p.page=?3
             WHERE v.artifact_id=?1 AND v.version=?2",params![id,version,page],|r|Ok(json!({
             "title":r.get::<_,String>(0)?,"kind":r.get::<_,String>(1)?,"content":r.get::<_,String>(2)?,
             "text":r.get::<_,Option<String>>(3)?,"mime":r.get::<_,Option<String>>(4)?
        }))).optional()?)
    })?.ok_or_else(||ReviewError::NotFound("No such revision.".into()))
}

pub fn media(db: &Db, id: &str, version: i64, page: i64) -> ReviewResult<(String, Vec<u8>)> {
    db.with(|c| {
        Ok(c.query_row(
            "SELECT mime,bytes FROM review_pages WHERE artifact_id=?1 AND version=?2 AND page=?3",
            params![id, version, page],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
    })?
    .ok_or_else(|| ReviewError::NotFound("This media page is unavailable.".into()))
}

/// Voice revisions are review-only proposals. In particular a returned model
/// response is never a workspace edit, a change of shield or a human decision.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RevisionInput {
    pub session_id: String,
    pub note_request_id: Option<String>,
    pub request_id: String,
    pub project_id: String,
    pub thread_id: String,
    pub worktree: String,
    pub instruction: String,
    pub artifact_id: Option<String>,
    pub expected_version: Option<i64>,
    pub expected_status: Option<String>,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub title: Option<String>,
    pub anchor: Option<Anchor>,
}

fn fingerprint(input: &RevisionInput) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(json!(input).to_string().as_bytes()))
}

fn visual_target(
    c: &rusqlite::Connection,
    q: &RevisionInput,
    masker: &SecretMasker,
) -> ReviewResult<Value> {
    let (pid, copy) = thread_scope(c, &q.thread_id)?;
    if pid != normalize_project_id(Some(&q.project_id))
        || copy != q.worktree
        || q.session_id.trim().is_empty()
        || q.request_id.len() < 8
        || q.request_id.len() > 120
        || q.instruction.trim().is_empty()
        || q.instruction.len() > 12000
    {
        return Err(wrong_owner());
    }
    let Some(aid) = &q.artifact_id else {
        if q.anchor.is_some() || q.expected_status.is_some() || q.expected_version.is_some() {
            return Err(wrong_owner());
        }
        let supplied = q.title.as_deref().map(str::trim).filter(|s| {
            !s.is_empty() && s.chars().count() <= 180 && !s.chars().any(char::is_control)
        });
        return Ok(json!({"title":masker.mask(supplied.unwrap_or("Web mockup")),"html":""}));
    };
    let version = q.expected_version.ok_or_else(stale_version)?;
    comment_scope(c, &pid, &q.thread_id, Some(&copy), Some(aid), version)?;
    if q.expected_status.as_deref() != Some("pending") {
        return Err(invalid(
            "Reopen the current version before requesting a live change.",
        ));
    }
    let (title, html): (String, String) = c
        .query_row(
            "SELECT title,content FROM artifacts WHERE id=?1 AND thread_id=?2
       AND version=?3 AND kind='html' AND preview_url='' AND status='pending'",
            params![aid, q.thread_id, version],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(stale_version)?;
    if let Some(a) = &q.anchor {
        a.validate(c, aid, version)?;
    }
    Ok(json!({"title":masker.mask(&title),"html":masker.mask(&html),"anchor":q.anchor}))
}

pub fn revision_source(db: &Db, q: &RevisionInput, masker: &SecretMasker) -> ReviewResult<Value> {
    review_transaction(db, |c| {
        let source = visual_target(c, q, masker)?;
        let now = now_ms();
        c.execute(
            "DELETE FROM review_voice_requests WHERE created_at<?1",
            [now - 86_400_000],
        )?;
        // An older answer must never replace the mockup the caller is now discussing.
        c.execute(
            "UPDATE review_voice_requests SET active=0 WHERE session_id=?1 AND active=1",
            [&q.session_id],
        )?;
        let n=c.execute("INSERT OR IGNORE INTO review_voice_requests(request_id,session_id,signature,active,created_at)
           VALUES(?1,?2,?3,1,?4)",params![q.request_id,q.session_id,fingerprint(q),now])?;
        if n != 1 {
            return Err(ReviewError::Conflict(
                "This request was already received. Check the current review.".into(),
            ));
        }
        Ok(source)
    })
}

pub fn revise(
    db: &Db,
    input: RevisionInput,
    html: &str,
    masker: &SecretMasker,
) -> ReviewResult<Value> {
    let title = db.with(|c| Ok(visual_target(c, &input, masker)))??["title"]
        .as_str()
        .unwrap_or("Web mockup")
        .to_owned();
    let save = Save {
        project_id: input.project_id.clone(),
        thread_id: input.thread_id.clone(),
        worktree: input.worktree.clone(),
        artifact_id: input.artifact_id.clone(),
        expected_version: input.expected_version,
        expected_status: input.expected_status.clone(),
        title,
        kind: "html".into(),
        content: Some(html.to_owned()),
        source_message_id: None,
        file_name: None,
        data_url: None,
    };
    save_inner(db, save, masker, Some(&input))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_revisions_commit_once_on_the_same_selected_pending_copy() {
        let db = Db::open_in_memory(&std::env::temp_dir()).unwrap();
        let masker = SecretMasker::new();
        db.with(|c| {
            Ok(c.execute_batch(
                "INSERT INTO threads (id,project_id,worktree_path,title,created_at,updated_at)
             VALUES ('chat','p','copy','Chat',1,1),('unrelated','p','copy','Elsewhere',1,1);",
            )?)
        })
        .unwrap();
        let mut request: RevisionInput = serde_json::from_value(json!({
            "projectId":"p","worktree":"copy","threadId":"chat","instruction":"Show my store.",
            "provider":"local","model":"fixture","requestId":"initial-wireframe","sessionId":"a"
        }))
        .unwrap();
        let issue = |q: &RevisionInput| revision_source(&db, q, &masker);
        let commit = |q: &RevisionInput, html: &str| revise(&db, q.clone(), html, &masker);
        assert!(commit(&request, "unrequested").is_err());
        assert_eq!(issue(&request).unwrap()["html"], "");
        assert!(issue(&request).is_err());
        let original = commit(&request, "<h1>Old</h1>").unwrap()["artifact"].clone();
        assert_eq!(original["status"], "pending");
        assert!(commit(&request, "duplicate").is_err());

        request.request_id = "mark-correction".into();
        request.note_request_id = Some("note".into());
        request.artifact_id = Some(original["id"].as_str().unwrap().into());
        request.expected_version = Some(1);
        request.expected_status = Some("pending".into());
        request.anchor = Some(Anchor {
            region: Some([92., 10., 2., 2.]),
            ..Default::default()
        });
        request.instruction = "Move the logo".into();
        let mut elsewhere = request.clone();
        elsewhere.thread_id = "unrelated".into();
        assert!(issue(&elsewhere).is_err());
        elsewhere = request.clone();
        elsewhere.worktree = "main".into();
        assert!(issue(&elsewhere).is_err());
        let first = issue(&request).unwrap();
        assert_eq!(first["html"], "<h1>Old</h1>");
        assert_eq!(first["anchor"]["region"], json!([92., 10., 2., 2.]));
        let mut changed = request.clone();
        changed.instruction = "Changed instructions".into();
        assert!(commit(&changed, "unreviewed").is_err());

        let stale = request.clone();
        request.request_id = "correction-replaced".into();
        request.anchor = Some(Anchor {
            region: Some([10., 8., 6., 2.]),
            ..Default::default()
        });
        issue(&request).unwrap();
        assert!(commit(&stale, "late").is_err());
        let result = commit(&request, "<h1>Revised</h1>").unwrap()["artifact"].clone();
        assert_eq!(result["status"], "pending");
        assert_eq!(result["id"], original["id"]);
        assert_eq!(result["version"], 2);
        request.request_id = "wrong-version".into();
        assert!(issue(&request).is_err());
        request.expected_version = Some(2);
        issue(&request).unwrap();
        db.with(|c| Ok(c.execute("UPDATE artifacts SET status='approved'", [])?))
            .unwrap();
        assert!(commit(&request, "after approval").is_err());
        let history = versions(&db, original["id"].as_str().unwrap()).unwrap();
        assert_eq!(history["versions"].as_array().unwrap().len(), 2);
        assert!(history["decisions"].as_array().unwrap().is_empty());
    }
}
