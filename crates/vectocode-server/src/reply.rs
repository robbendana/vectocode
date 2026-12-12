//! Replies quote a currently visible chat message. The original expected text is
//! used to reject stale selections, then discarded before saving the reply.
use super::{ApiError, Value, json};
use serde::Deserialize;
use vectocode_core::{db::Db, vault::SecretMasker};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Source {
    project_id: String,
    thread_id: String,
    worktree: String,
    message_id: String,
    selection: String,
    expected_content: String,
}

fn plain(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

// Strip only common inline delimiters and destination URLs. Plain selections
// such as identifier_names and code with punctuation match the raw source first.
fn rendered(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for line in raw.lines() {
        let line = line
            .trim_start()
            .trim_start_matches(['>', '#'])
            .trim_start();
        let mut tail = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .unwrap_or(line);
        while let Some((prefix, after)) = tail.split_once('[') {
            out.push_str(prefix);
            if let Some((label, suffix)) = after.split_once("](")
                && let Some((_, remaining)) = suffix.split_once(')')
            {
                out.push_str(label);
                tail = remaining;
            } else {
                out.push('[');
                tail = after;
            }
        }
        out.push_str(tail);
        out.push('\n');
    }
    plain(
        &out.replace(['*', '\u{0060}'], "")
            .replace("__", "")
            .replace("~~", ""),
    )
}

impl Source {
    pub(super) fn check(
        &self,
        db: &Db,
        thread: &Value,
        content: &str,
        masker: &SecretMasker,
    ) -> Result<Value, ApiError> {
        let stale = || {
            ApiError::conflict(
                "stale_reply",
                "The original message or checkout changed. Select the quote again in its chat.",
            )
        };
        if self.project_id != thread["projectId"].as_str().unwrap_or("default")
            || thread["id"] != self.thread_id
            || thread["worktree"] != self.worktree
            || thread["archived"] == true
            || self.message_id.is_empty()
            || self.expected_content.len() > 256 * 1024
            || self.selection.trim().is_empty()
            || self.selection.chars().count() > 6000
            || self.selection.contains('\r')
            || self.selection.contains('\0')
        {
            return Err(stale());
        }
        let prefix = format!("> {}\n\n", self.selection.replace('\n', "\n> "));
        if content
            .strip_prefix(&prefix)
            .is_none_or(|s| s.trim().is_empty())
            || !(plain(&self.expected_content).contains(&plain(&self.selection))
                || rendered(&self.expected_content).contains(&plain(&self.selection)))
        {
            return Err(ApiError::bad_request(
                "invalid_reply",
                "Check the quote and enter your reply.",
            ));
        }
        let current=db.with(|c| Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages m JOIN threads t ON t.id=m.thread_id
             WHERE m.id=?1 AND m.thread_id=?2 AND t.project_id=?3 AND t.archived=0
             AND (t.project_id='default' OR EXISTS(SELECT 1 FROM projects p WHERE p.id=t.project_id AND p.archived=0))
             AND COALESCE(NULLIF(t.worktree_path,''),'main')=?4 AND m.content=?5
             AND ((m.role IN ('user','assistant') AND m.kind='chat') OR (m.role='assistant' AND m.kind='plan')))",
            rusqlite::params![self.message_id,self.thread_id,self.project_id,self.worktree,self.expected_content],|r|r.get::<_,bool>(0),
        )?)).map_err(|_|stale())?;
        if !current {
            return Err(stale());
        }
        Ok(
            json!({"messageId":self.message_id,"projectId":self.project_id,"threadId":self.thread_id,"worktree":self.worktree,
            "selection":masker.mask(&self.selection)}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reply_checks_formatted_text_kind_scope_revision_and_exact_prompt() {
        let root = std::env::temp_dir().join(format!("vc-reply-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&root).unwrap();
        let masker = SecretMasker::new();
        let mut reply = Source {
            project_id: "default".into(),
            thread_id: "t".into(),
            worktree: "main".into(),
            message_id: "m".into(),
            selection: "plain bold text".into(),
            expected_content: "Old plain **bold** [text](url).".into(),
        };
        let t = json!({"id":"t","worktree":"main"});
        db.with(|c|{
            c.execute("INSERT INTO threads(id,project_id,title,worktree_path,created_at,updated_at) VALUES('t','default','Demo','main',1,1)",[])?;
            c.execute("INSERT INTO messages(id,thread_id,role,kind,content,created_at)VALUES('m','t','assistant','chat',?1,1)",[&reply.expected_content])?;
            Ok(())
        }).unwrap();
        let prompt = "> plain bold text\n\nExplain that";
        let data = reply
            .check(&db, &t, prompt, &masker)
            .map_err(|e| e.message)
            .unwrap();
        assert!(data.get("expectedContent").is_none());
        assert_eq!(data["messageId"], "m");
        assert!(reply.check(&db, &t, "No quote", &masker).is_err());
        reply.worktree = "new".into();
        assert!(reply.check(&db, &t, prompt, &masker).is_err());
        reply.worktree = "main".into();
        for (role, kind, ok) in [
            ("user", "chat", true),
            ("assistant", "plan", true),
            ("system", "chat", false),
            ("assistant", "voice_turn", false),
            ("tool", "chat", false),
        ] {
            db.with(|c| {
                c.execute("UPDATE messages SET role=?1,kind=?2", [role, kind])?;
                Ok(())
            })
            .unwrap();
            assert_eq!(reply.check(&db, &t, prompt, &masker).is_ok(), ok);
        }
        db.with(|c| {
            c.execute(
                "UPDATE messages SET role='assistant',content=content||' changed'",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        assert!(reply.check(&db, &t, prompt, &masker).is_err());
        drop(db);
        let _ = std::fs::remove_dir_all(root);
    }
}
