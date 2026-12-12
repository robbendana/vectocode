use super::*;
use crate::adapters::override_test_adapter_mode;
use crate::git::run_git;

const RUN: &str = "run-test";
struct Fixture {
    db: Db,
    dir: PathBuf,
    root: PathBuf,
    settings: SettingsStore,
    limiter: HeavyBuildLimiter,
    masker: SecretMasker,
    base: String,
}

impl Fixture {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("vc-checks-{}", uuid::Uuid::new_v4()));
        let root = dir.join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let db = Db::open_in_memory(&dir).unwrap();
        let settings = SettingsStore::new(dir.clone(), json!({}));
        let limiter = HeavyBuildLimiter::new();
        let masker = SecretMasker::default();
        masker.add_secret("local-candidate-secret");
        run_git(&root, &["init"]).unwrap();
        std::fs::write(root.join("entry.txt"), "initial\n").unwrap();
        std::fs::write(
            root.join("package.json"),
            json!({"scripts":{
                "lint":"node -e \"process.exit(0)\"",
                "test":"node -e \"process.exit(2)\"",
                "build":"node -e \"require('fs').writeFileSync('built.txt','yes')\"",
                "test:ui":"node -e \"process.exit(0)\""
            }})
            .to_string(),
        )
        .unwrap();
        run_git(&root, &["add", "entry.txt", "package.json"]).unwrap();
        run_git(
            &root,
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@local",
                "commit",
                "-m",
                "test",
            ],
        )
        .unwrap();
        let base = crate::evidence::head_commit(&root).unwrap();
        db.with(|c|{
            c.execute("INSERT INTO projects(id,name,path,created_at,updated_at)VALUES('one','Store',?1,1,1)",[root.to_str().unwrap()])?;
            c.execute("INSERT INTO threads(id,project_id,title,shield_mode,created_at,updated_at)VALUES('task','one','Example','Balanced',1,1)",[])?;
            c.execute("INSERT INTO runs(id,project_id,thread_id,status,started_at) VALUES(?1,'one','task','completed',1)",[RUN])?;
            Ok(())
        }).unwrap();
        baseline(&db, RUN, None, &root);
        Self {
            db,
            dir,
            root,
            settings,
            limiter,
            masker,
            base,
        }
    }

    async fn snapshot(&self) {
        evaluate(
            &self.db,
            RUN,
            None,
            "main",
            &self.root,
            Some(&self.base),
            &self.masker,
        )
        .await;
    }
    async fn edit(&self) {
        std::fs::write(
            self.root.join("entry.txt"),
            "changed local-candidate-secret\n",
        )
        .unwrap();
        self.snapshot().await;
    }
    fn report(&self) -> Value {
        reports(&self.db, RUN).unwrap()["reports"][0].clone()
    }
    fn action(&self, kind: &str) -> Action {
        serde_json::from_value(
            json!({"projectId":"one","threadId":"task","revision":self.report()["revision"],
            "action":"run","kind":kind,"confirmed":true}),
        )
        .unwrap()
    }
    async fn run(&self, action: Action) -> Result<(), String> {
        decide(
            &self.db,
            &self.settings,
            &self.masker,
            &self.limiter,
            RUN,
            action,
        )
        .await
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[tokio::test]
async fn all_modes_preserve_distinct_reports_and_change_detection() {
    let f = Fixture::new();
    f.snapshot().await;
    let no_change = f.report();
    assert_eq!(no_change["checks"].as_array().unwrap().len(), 5);
    assert!(
        no_change["checks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["status"] == "inapplicable" && c["command"].is_null())
    );
    let new = f.root.join("new.rs");
    std::fs::write(&new, "a").unwrap();
    assert_eq!(f.report()["freshness"], "stale");
    f.snapshot().await;
    let changed = f.report();
    assert_eq!(changed["freshness"], "current");
    assert_eq!(changed["checks"][0]["command"], "npm run lint");
    assert_eq!(changed["checks"][3]["kind"], "ui");
    assert_eq!(changed["checks"][4]["status"], "pending");
    assert!(!f.root.join("built.txt").exists());
    evaluate(
        &f.db,
        RUN,
        Some("Tester"),
        "main",
        &f.root,
        Some(&f.base),
        &f.masker,
    )
    .await;
    assert_eq!(
        reports(&f.db, RUN).unwrap()["reports"][1]["worker"],
        "Tester"
    );
    std::fs::write(new, "b").unwrap();
    let after = f.report();
    assert_eq!(after["freshness"], "stale");
    assert!(after["checks"][0]["command"].is_null());
    std::fs::remove_file(f.root.join("package.json")).unwrap();
    f.snapshot().await;
    assert_eq!(f.report()["checks"][2]["status"], "blocked");
}

#[tokio::test]
async fn verification_requires_current_checkout_exact_scope_permissions_and_explicit_consent() {
    let f = Fixture::new();
    f.edit().await;
    let mut a = f.action("build");
    a.confirmed = false;
    assert!(f.run(a).await.is_err());
    let mut a = f.action("build");
    a.thread_id = "other".into();
    assert!(f.run(a).await.is_err());
    let mut a = f.action("build");
    a.worker = Some("Other".into());
    assert!(f.run(a).await.is_err());
    f.db.with(|c| {
        c.execute("UPDATE threads SET shield_mode='Plan'", [])?;
        Ok(())
    })
    .unwrap();
    assert!(f.run(f.action("build")).await.is_err());
    f.db.with(|c| {
        c.execute("UPDATE threads SET shield_mode='Balanced'", [])?;
        Ok(())
    })
    .unwrap();
    let a = f.action("build");
    std::fs::write(f.root.join("entry.txt"), "after approval").unwrap();
    assert!(f.run(a).await.is_err());
    assert!(!f.root.join("built.txt").exists());
}

#[tokio::test]
async fn signed_off_checks_record_observed_exits_and_distinguish_manual_ux() {
    let f = Fixture::new();
    f.edit().await;
    let mut ux = f.action("ux");
    ux.action = "ux".into();
    ux.note = Some("Checked keyboard focus and local-candidate-secret".into());
    ux.passed = Some(true);
    f.run(ux).await.unwrap();
    let report = f.report();
    assert_eq!(report["checks"][4]["status"], "passed");
    assert!(
        report["checks"][4]["reason"]
            .as_str()
            .unwrap()
            .contains("Manual review")
    );
    assert!(!report.to_string().contains("local-candidate-secret"));
    // npm is optional on installed desktops. When present this exercises a
    // real, disposable project command with no dependencies or network.
    if crate::adapters::which_bin("npm") {
        f.run(f.action("lint")).await.unwrap();
        assert_eq!(f.report()["checks"][0]["status"], "passed");
        f.run(f.action("tests")).await.unwrap();
        assert_eq!(f.report()["checks"][2]["status"], "failed");
        f.run(f.action("ui")).await.unwrap();
        assert_eq!(f.report()["checks"][3]["status"], "passed");
        assert!(f.run(f.action("build")).await.is_err());
        assert!(f.root.join("built.txt").is_file());
        assert_eq!(f.report()["freshness"], "stale");
    }
}

#[tokio::test]
async fn independent_review_is_separate_pinned_masked_and_never_approval() {
    let _adapter = override_test_adapter_mode(true);
    let f = Fixture::new();
    let target = Target {
        model: "local:fixture".into(),
        provider: "local".into(),
    };
    request_review(&f.db, RUN, Some(&target)).unwrap();
    f.edit().await;
    assert_eq!(f.report()["review"]["status"], "pending");
    let mut a = f.action("ux");
    a.action = "review".into();
    a.reviewer = Some(Target {
        provider: "local".into(),
        model: "local:other".into(),
    });
    assert!(f.run(a).await.is_err());
    let mut a = f.action("ux");
    a.action = "review".into();
    f.run(a).await.unwrap();
    let report = f.report();
    assert_eq!(report["review"]["status"], "reported");
    assert!(
        report["review"]["reason"]
            .as_str()
            .unwrap()
            .contains("Simulated review")
    );
    assert_eq!(report["checks"][0]["status"], "pending");
    assert!(!report.to_string().contains("local-candidate-secret"));
    let mut retry = f.action("ux");
    retry.action = "review".into();
    assert!(f.run(retry).await.is_err());
    let count =
        f.db.with(|c| {
            Ok(
                c.query_row("SELECT count(*) FROM run_token_usage", [], |r| {
                    r.get::<_, i64>(0)
                })?,
            )
        })
        .unwrap();
    assert_eq!(count, 1);
}
