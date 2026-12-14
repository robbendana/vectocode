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

fn strip_numbered_list_prefix(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i > 0
        && i + 1 < bytes.len()
        && matches!(bytes[i], b'.' | b')')
        && bytes[i + 1] == b' '
    {
        &line[i + 2..]
    } else {
        line
    }
}

fn strip_emphasis_underscores(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (idx, &ch) in chars.iter().enumerate() {
        if ch == '_' {
            let prev_alnum = idx > 0 && chars[idx - 1].is_alphanumeric();
            let next_alnum = idx + 1 < chars.len() && chars[idx + 1].is_alphanumeric();
            if prev_alnum && next_alnum {
                out.push(ch);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn word_tokens(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                current.push(lc);
            }
        } else if !current.is_empty() {
            tokens.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn contains_token_subsequence(haystack: &[String], needle: &[String]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|window| window == needle)
}

// Strip common Markdown block/inline syntax and link URLs so browser text
// selections match the saved Markdown message. Plain selections (e.g.
// identifier_names and code with punctuation) still match raw source first.
fn rendered(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for line in raw.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            continue;
        }
        // Skip pure Markdown table divider rows like `| --- | :---: |`.
        if trimmed.contains('|')
            && trimmed
                .chars()
                .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
        {
            continue;
        }
        let mut cur = trimmed;
        loop {
            let next = cur.trim_start_matches(['>', '#']).trim_start();
            if next.len() == cur.len() {
                break;
            }
            cur = next;
        }
        let mut tail = cur
            .strip_prefix("- ")
            .or_else(|| cur.strip_prefix("* "))
            .or_else(|| cur.strip_prefix("+ "))
            .unwrap_or_else(|| strip_numbered_list_prefix(cur));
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
    let cleaned = out
        .replace(['*', '\u{0060}'], "")
        .replace("~~", "")
        .replace('|', " ");
    plain(&strip_emphasis_underscores(&cleaned))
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
        let sel_norm = self.selection.replace("\r\n", "\n").replace('\r', "\n");
        if self.project_id != thread["projectId"].as_str().unwrap_or("default")
            || thread["id"] != self.thread_id
            || thread["worktree"] != self.worktree
            || thread["archived"] == true
            || self.message_id.is_empty()
            || self.expected_content.len() > 256 * 1024
            || sel_norm.trim().is_empty()
            || sel_norm.chars().count() > 6000
            || sel_norm.contains('\0')
        {
            return Err(stale());
        }
        let content_norm = content.replace("\r\n", "\n").replace('\r', "\n");
        let prefix = format!("> {}\n\n", sel_norm.replace('\n', "\n> "));
        let sel_plain = plain(&sel_norm);
        let rendered_expected = rendered(&self.expected_content);
        let quote_matches = plain(&self.expected_content).contains(&sel_plain)
            || rendered_expected.contains(&sel_plain)
            || contains_token_subsequence(&word_tokens(&rendered_expected), &word_tokens(&sel_norm));
        if content_norm
            .strip_prefix(&prefix)
            .is_none_or(|s| s.trim().is_empty())
            || !quote_matches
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
            "selection":masker.mask(&sel_norm)}),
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

    #[test]
    fn reply_accepts_windows_crlf_and_rich_markdown_and_rejects_fabricated_quotes() {
        let root = std::env::temp_dir().join(format!("vc-reply-md-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&root).unwrap();
        let masker = SecretMasker::new();
        let markdown = concat!(
            "## Next Steps\n",
            "- First bullet with `cargo test`\n",
            "+ Plus bullet with *star italic* and _underscore italic_\n",
            "1. Numbered step one\n",
            "2) Numbered step two with [Guide](https://example.com)\n",
            "| Column | Value |\n",
            "| --- | --- |\n",
            "| Theme | Platinum |\n",
            "```rust\n",
            "fn run_check() {}\n",
            "```"
        );
        let t = json!({"id":"t2","worktree":"main"});
        db.with(|c| {
            c.execute(
                "INSERT INTO threads(id,project_id,title,worktree_path,created_at,updated_at) VALUES('t2','default','Markdown','main',1,1)",
                [],
            )?;
            c.execute(
                "INSERT INTO messages(id,thread_id,role,kind,content,created_at) VALUES('m2','t2','assistant','chat',?1,1)",
                [markdown],
            )?;
            Ok(())
        })
        .unwrap();

        // (a) Windows CRLF multi-line selection passes and returns normalized LF selection.
        let win_reply = Source {
            project_id: "default".into(),
            thread_id: "t2".into(),
            worktree: "main".into(),
            message_id: "m2".into(),
            selection: "Next Steps\r\nFirst bullet with cargo test".into(),
            expected_content: markdown.into(),
        };
        let win_prompt = "> Next Steps\r\n> First bullet with cargo test\r\n\r\nClarify step one";
        let win_ok = win_reply
            .check(&db, &t, win_prompt, &masker)
            .map_err(|e| e.message)
            .unwrap();
        assert_eq!(
            win_ok["selection"],
            "Next Steps\nFirst bullet with cargo test"
        );

        // (b) Rich Markdown (bullets, numbered lists, italics, links, table, fenced code) passes.
        let md_sel = concat!(
            "Plus bullet with star italic and underscore italic\n",
            "Numbered step one\n",
            "Numbered step two with Guide\n",
            "Column Value\n",
            "Theme Platinum\n",
            "fn run_check() {}"
        );
        let md_reply = Source {
            project_id: "default".into(),
            thread_id: "t2".into(),
            worktree: "main".into(),
            message_id: "m2".into(),
            selection: md_sel.into(),
            expected_content: markdown.into(),
        };
        let md_prompt = format!("> {}\n\nApply these changes", md_sel.replace('\n', "\n> "));
        assert!(md_reply.check(&db, &t, &md_prompt, &masker).is_ok());

        // (c) Fabricated quote not present in source message still fails.
        let bogus_reply = Source {
            project_id: "default".into(),
            thread_id: "t2".into(),
            worktree: "main".into(),
            message_id: "m2".into(),
            selection: "This sentence never appeared in the message".into(),
            expected_content: markdown.into(),
        };
        let bogus_prompt = "> This sentence never appeared in the message\n\nExplain";
        assert!(bogus_reply.check(&db, &t, bogus_prompt, &masker).is_err());

        drop(db);
        let _ = std::fs::remove_dir_all(root);
    }
}
