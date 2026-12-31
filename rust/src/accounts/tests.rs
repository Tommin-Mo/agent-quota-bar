use super::*;
fn take(a: &mut Accounts, event: Action, input: &Value, cfg: &Value) -> Effect {
    a.handle(&event, input, cfg, Path::new("fixture"))
}
fn op(name: &str) -> Action {
    Action::AccountOp(name.into())
}
fn click(a: &mut Accounts, event: Action, cfg: &Value) -> Effect {
    take(a, event, &Value::Null, cfg)
}

fn cards(count: usize, active: usize) -> Value {
    let rows: Vec<_> = (1..=count).map(|i| json!({
        "id":format!("card-{i}"), "label":if i == 2 || i == 6 { "团队".to_owned() } else {format!("工作{i}")},
        "account":format!("private-identity-{i}"),
        "credentials":{"token":format!("private-token-{i}")}
    })).collect();
    json!({"providers":{"claude":{"activeAccount":format!("card-{active}"),"token":format!("private-token-{active}"),"accounts":rows}}})
}
fn card_scene(page: &Accounts, cfg: &Value) -> Scene {
    page.scene(Theme::new(Style::Forest, false), cfg, &Value::Null)
}
fn rendered(scene: &Scene, text: &str) -> bool {
    scene
        .paint
        .iter()
        .any(|p| matches!(p, Paint::Text(_, s, ..) if s == text))
}
#[test]
fn account_controls_have_distinct_private_labels_across_pages() {
    let cfg = cards(7, 1);
    let mut page = Accounts::new("claude");
    let mut labels = std::collections::HashSet::new();
    for n in 1..=7 {
        if n == 6 {
            click(&mut page, Action::Page(1), &cfg);
        }
        let scene = card_scene(&page, &cfg);
        let id = format!("card-{n}");
        for action in [
            Action::Edit(id.clone()),
            Action::Remove(id.clone()),
            Action::Activate(id),
        ] {
            if n == 1 && matches!(action, Action::Activate(_)) {
                continue;
            }
            let b = scene.targets.iter().find(|b| b.action == action).unwrap();
            assert!(labels.insert(b.label.clone()));
            assert!(b.label.starts_with(&format!("第 {n} 个账户，")));
            for sensitive in ["团队", "工作", "private", "card-"] {
                assert!(!b.label.contains(sensitive));
            }
        }
    }
    click(&mut page, Action::Activate("card-6".into()), &cfg);
    let scene = card_scene(&page, &cfg);
    let cancel = scene
        .targets
        .iter()
        .find(|b| b.action == Action::CancelAccount)
        .unwrap();
    assert!(cancel.enabled && cancel.label == "第 6 个账户，取消");
    click(&mut page, cancel.action.clone(), &cfg);
    assert!(page.pending.is_none());
}
#[test]
fn account_controls_match_settings_switches_without_resizing_hit_areas() {
    for style in Style::ALL {
        for dark in [false, true] {
            let theme = Theme::new(style, dark);
            for on in [false, true] {
                let mut cfg = aqb_services::default_config();
                cfg["providers"]["opencode"]["costEnabled"] = json!(on);
                let account = Accounts::new("opencode").scene(theme, &cfg, &Value::Null);
                let settings = crate::settings::Settings {
                    tab: crate::settings::AUTOMATION_TAB,
                    login: json!({"status": if on { "enabled" } else { "notRegistered" }, "enabled": on}),
                    ..Default::default()
                }.scene(theme, &cfg, &Value::Null, 0);
                for (scene, action, hit) in [
                    (&account, op("cost"), rect(514., 169.5, 44., 29.)),
                    (&settings, Action::LoginItem, rect(702., 417., 42., 32.)),
                ] {
                    let target = scene.targets.iter().find(|b| b.action == action).unwrap();
                    assert_eq!(target.kind, Native::Toggle(on));
                    assert_eq!(target.rect, hit);
                    let track = rect(hit.mid_x() - 19., hit.mid_y() - 11., 38., 22.);
                    let thumb = rect(track.x + if on { 18. } else { 2. }, track.y + 2., 18., 18.);
                    let edge = if on { theme.accent } else { theme.muted };
                    assert!(scene.paint.contains(&Paint::Frame(track, edge, 11., 1.)));
                    assert!(scene
                        .paint
                        .iter()
                        .any(|p| matches!(p, Paint::Box(r, _, 9.) if *r == thumb)));
                    if !on {
                        assert!(scene.paint.contains(&Paint::Frame(thumb, edge, 9., 1.)));
                    }
                }
            }
        }
    }
}
#[test]
fn opens_at_current_and_duplicate_names_are_distinct_across_pages() {
    let cfg = cards(6, 6);
    let mut page = Accounts::new("claude");
    let scene = card_scene(&page, &cfg);
    assert!(rendered(&scene, "使用中") && rendered(&scene, "2 · 团队"));
    assert!(scene
        .targets
        .iter()
        .any(|t| t.action == Action::Edit("card-6".into()) && t.label == "第 6 个账户，编辑"));
    inspect(&page, &cfg);
    click(&mut page, Action::Page(-1), &cfg);
    let scene = card_scene(&page, &cfg);
    assert!(rendered(&scene, "1 · 团队") && rendered(&scene, "工作1"));
    assert!(scene
        .targets
        .iter()
        .any(|t| t.action == Action::Activate("card-2".into()) && t.label == "第 2 个账户，切换"));
    click(&mut page, Action::Remove("card-2".into()), &cfg);
    assert!(rendered(&card_scene(&page, &cfg), "确认移除「1 · 团队」？"));
    inspect(&page, &cfg);
}
#[test]
fn sixth_saved_card_is_visible_whether_or_not_it_is_activated() {
    let cfg = cards(5, 1);
    for activate in [false, true] {
        let mut page = Accounts::new("claude");
        click(&mut page, Action::Add, &cfg);
        if !activate {
            click(&mut page, op("activate"), &cfg);
        }
        let fields = json!({"label":"新团队","token":"private-new"});
        assert!(matches!(
            take(&mut page, Action::SaveAccount, &fields, &cfg),
            Effect::Verify(_)
        ));
        let Effect::Write(change) = page.verified(true, "") else {
            panic!()
        };
        let saved = aqb_services::account_candidate(&cfg, &change).unwrap();
        page.written(true, "");
        let scene = card_scene(&page, &saved);
        assert!(rendered(&scene, "新团队") && rendered(&scene, "2 / 2"));
        assert_eq!(rendered(&scene, "使用中"), activate);
        inspect(&page, &saved);
        let reopened = card_scene(&Accounts::new("claude"), &saved);
        assert!(rendered(&reopened, "使用中"));
        assert_eq!(rendered(&reopened, "新团队"), activate);
        if !activate {
            let key = text(&saved["providers"]["claude"]["accounts"][5]["id"]);
            click(&mut page, Action::Remove(key.into()), &saved);
            let Effect::Write(change) = click(&mut page, op("delete"), &saved) else {
                panic!()
            };
            let reduced = aqb_services::account_candidate(&saved, &change).unwrap();
            page.written(true, "");
            let scene = card_scene(&page, &reduced);
            assert!(rendered(&scene, "工作1") && rendered(&scene, "使用中"));
            assert!(!scene
                .targets
                .iter()
                .any(|t| matches!(t.action, Action::Page(_))));
        }
    }
}
#[test]
fn failed_switch_on_another_page_keeps_the_old_selection_and_target() {
    let cfg = cards(6, 1);
    let mut page = Accounts::new("claude");
    click(&mut page, Action::Page(1), &cfg);
    let select = Action::Activate("card-6".into());
    assert!(matches!(
        click(&mut page, select.clone(), &cfg),
        Effect::Verify(_)
    ));
    page.verified(false, "fixture-private-timeout");
    let scene = card_scene(&page, &cfg);
    assert!(page.problem && page.notice.contains("未切换"));
    assert!(rendered(&scene, "2 · 团队") && !rendered(&scene, "使用中"));
    assert!(scene
        .targets
        .iter()
        .any(|t| t.action == select && t.enabled));
    inspect(&page, &cfg);
    click(&mut page, Action::Page(-1), &cfg);
    assert!(rendered(&card_scene(&page, &cfg), "使用中"));
}

#[test]
fn legacy_alias_fallbacks_never_echo_identifiers_credentials_or_login_files() {
    let mut cfg = cards(5, 1);
    let rows = &mut cfg["providers"]["claude"]["accounts"];
    rows[0]["label"] = json!("private-token-1");
    rows[1]["label"] = json!("private-identity-2");
    rows[2]["label"] = json!("~/fixture/private-login.json");
    rows[3]["label"] = json!("");
    rows[4]["label"] = json!("未命名账户");
    let mut page = Accounts::new("claude");
    let scene = card_scene(&page, &cfg);
    assert!(rendered(&scene, "4 · 未命名账户") && rendered(&scene, "5 · 未命名账户"));
    inspect(&page, &cfg);
    click(&mut page, Action::Edit("card-2".into()), &cfg);
    inspect(&page, &cfg);
    assert!(card_scene(&page,&cfg).targets.iter().any(|t|
        matches!(&t.kind, Native::Edit{key,placeholder,secret:true,..} if key=="account" && placeholder.contains("不显示"))));
    click(&mut page, Action::CancelAccount, &cfg);
    click(&mut page, Action::Remove("card-2".into()), &cfg);
    assert!(rendered(
        &card_scene(&page, &cfg),
        "确认移除「2 · 未命名账户」？"
    ));
    inspect(&page, &cfg);
}

#[test]
fn failed_save_never_changes_page_and_a_retry_reveals_only_its_own_card() {
    let cfg = cards(5, 1);
    let mut page = Accounts::new("claude");
    click(&mut page, Action::Add, &cfg);
    click(&mut page, op("activate"), &cfg);
    let input = json!({"label":"新建","token":"private-uncommitted"});
    assert!(matches!(
        take(&mut page, Action::SaveAccount, &input, &cfg),
        Effect::Verify(_)
    ));
    assert!(matches!(page.verified(true, ""), Effect::Write(_)));
    page.written(false, "private-error");
    assert!(page.problem && page.draft.is_some());
    inspect(&page, &cfg);
    assert!(matches!(
        click(&mut page, Action::SaveAccount, &cfg),
        Effect::Verify(_)
    ));
    let Effect::Write(change) = page.verified(true, "") else {
        panic!()
    };
    let mut saved = aqb_services::account_candidate(&cfg, &change).unwrap();
    page.written(true, "");
    for i in 0..5 {
        saved=aqb_services::account_candidate(&saved,&json!({"op":"add","provider":"claude","label":format!("后加{i}"),"credentials":{"token":"private-extra"},"makeActive":false})).unwrap();
    }
    let scene = card_scene(&page, &saved);
    assert!(rendered(&scene, "2 / 3") && rendered(&scene, "新建"));
    assert!(!rendered(&scene, "使用中"));
    inspect(&page, &saved);
}
#[test]
fn cached_status_is_never_more_successful_than_the_original_observation() {
    let cfg = json!({"providers":{"opencode":{"apiKey":"fixture-private","mode":"go"}}});
    let page = Accounts::new("opencode");
    for (status, expected) in [
        ("error", "登录已失效"),
        ("unconfigured", "待配置"),
        ("disabled", "已停用"),
        ("ok", "未返回额度"),
    ] {
        let snapshot = json!({"providers":[{
            "id":"opencode","cached":true,"status":status,
            "error":"HTTP 401 fixture-private","metrics":[]
        }]});
        let scene = format!(
            "{:?}",
            page.scene(Theme::new(Style::Ink, false), &cfg, &snapshot)
        );
        assert!(scene.contains(expected), "{status}");
        assert!(!scene.contains("上次读数") && !scene.contains("fixture-private"));
    }
    let snapshot = json!({"providers":[{
        "id":"opencode","status":"warn","cached":true,
        "metrics":[{"kind":"percent","label":"本周","remainingPercent":0}],
        "refreshError":"连接超时 fixture-private"
    }]});
    let scene = format!(
        "{:?}",
        page.scene(Theme::new(Style::Clay, true), &cfg, &snapshot)
    );
    assert!(scene.contains("连接超时") && scene.contains("上次读数") && scene.contains("0%"));
    assert!(!scene.contains("fixture-private"));
}

#[test]
fn failed_verification_reports_only_local_causes_and_never_commits() {
    let cfg = old();
    for (error, cause) in [
        ("HTTP 401 fixture-private", "登录已失效"),
        ("Go 额度访问受限 fixture-private", "Go 额度访问受限"),
        ("Go 密钥无效 fixture-private", "Go 密钥无效"),
        ("请求过于频繁 fixture-private", "请求过于频繁"),
        (
            "无法连接服务，请检查网络或代理 fixture-private",
            "检查网络与代理",
        ),
        ("请指定 OpenCode 工作区 ID fixture-private", "请指定工作区"),
        ("fixture-private", "验证失败"),
    ] {
        let mut page = Accounts::new("opencode");
        click(&mut page, Action::Edit("go".into()), &cfg);
        let Effect::Verify(_) = take(
            &mut page,
            Action::SaveAccount,
            &json!({"apiKey":"fixture-private-new"}),
            &cfg,
        ) else {
            panic!()
        };
        assert!(matches!(page.verified(false, error), Effect::Redraw));
        assert!(page.problem && page.notice.contains(cause) && page.notice.contains("未保存"));
        inspect(&page, &cfg);
        assert!(matches!(page.verified(true, ""), Effect::Redraw));
    }
    let mut page = Accounts::new("opencode");
    assert!(matches!(
        click(&mut page, Action::Activate("zen".into()), &cfg),
        Effect::Verify(_)
    ));
    assert!(matches!(
        page.verified(false, "timeout fixture-private"),
        Effect::Redraw
    ));
    assert!(page.notice.contains("连接超时") && page.notice.contains("未切换"));
    inspect(&page, &cfg);
}

#[test]
fn codex_login_helpers_available_only_on_the_relevant_fields() {
    let cfg = aqb_services::default_config();
    let mut page = Accounts::new("codex");
    click(&mut page, Action::Add, &cfg);
    let available = |page: &Accounts, action: Action| {
        page.scene(Theme::new(Style::Forest, false), &cfg, &Value::Null)
            .targets
            .iter()
            .any(|hit| hit.action == action && hit.enabled)
    };
    assert!(available(&page, op("copy-codex-login")));
    assert!(!available(&page, op("choose-codex-file")));
    click(&mut page, op("authPath"), &cfg);
    assert!(available(&page, op("choose-codex-file")));
    inspect(&page, &cfg);
    click(&mut page, op("manual"), &cfg);
    assert!(!available(&page, op("choose-codex-file")));
    assert!(!available(&page, op("copy-codex-login")));
}

#[test]
fn picking_login_only_fills_a_path_and_survives_a_redraw_until_verified() {
    let cfg = aqb_services::default_config();
    let mut page = Accounts::new("codex");
    click(&mut page, Action::Add, &cfg);
    assert!(matches!(
        take(
            &mut page,
            op("copy-codex-login"),
            &json!({"label":"Work"}),
            &cfg
        ),
        Effect::CopyCodexLogin
    ));
    click(&mut page, op("authPath"), &cfg);
    assert!(matches!(
        take(
            &mut page,
            op("choose-codex-file"),
            &json!({"account":"fixture-private"}),
            &cfg
        ),
        Effect::ChooseCodexFile
    ));
    for bad in [
        "",
        "auth.json",
        "https://example.invalid/auth.json",
        "/fixture/not.json.txt",
        "/fixture/\n.json",
    ] {
        page.select_codex_file(bad);
        assert!(page.problem);
        assert!(page.draft.as_ref().unwrap().values["authPath"].is_null());
    }
    // An intentionally nonexistent file. Choosing must never read it.
    let path = "/fixture/not-on-disk/测试 1/auth.json";
    page.select_codex_file(path);
    assert!(page.pending.is_none());
    assert!(!page.problem);
    page.preserve_draft(&json!({"authPath":path,"account":"","label":"Work team"}));
    inspect(&page, &cfg);
    let Effect::Verify(v) = click(&mut page, Action::SaveAccount, &cfg) else {
        panic!()
    };
    assert_eq!(v["providers"]["codex"]["authPath"], path);
    assert_eq!(v["providers"]["codex"]["useLocalLogin"], true);
    assert!(v["providers"]["codex"].get("token").is_none());
    let Effect::Write(change) = page.verified(true, "") else {
        panic!()
    };
    assert_eq!(
        change["credentials"],
        json!({"authPath":path,"useLocalLogin":true})
    );
    assert_eq!(change["label"], "Work team");
    assert_eq!(change["account"], "fixture-private");
}

#[test]
fn picker_late_completion_or_cleared_path_cannot_silently_restore_a_draft() {
    let cfg = aqb_services::default_config();
    let mut page = Accounts::new("codex");
    click(&mut page, Action::Add, &cfg);
    click(&mut page, op("authPath"), &cfg);
    page.select_codex_file("/unused/auth.json");
    page.preserve_draft(&json!({"label":"Test","authPath":""}));
    assert!(matches!(
        click(&mut page, Action::SaveAccount, &cfg),
        Effect::Redraw
    ));
    assert!(page.problem);
    click(&mut page, op("manual"), &cfg);
    page.select_codex_file("/unused/late.json");
    assert!(page.draft.as_ref().unwrap().values["authPath"].is_null());
    assert!(matches!(
        click(&mut page, op("copy-codex-login"), &cfg),
        Effect::Redraw
    ));
    assert!(matches!(
        click(&mut page, op("choose-codex-file"), &cfg),
        Effect::Redraw
    ));
    click(&mut page, Action::CancelAccount, &cfg);
    page.select_codex_file("/unused/late.json");
    assert!(page.draft.is_none());
}

#[test]
fn theme_redraw_preserves_masked_input_without_rendering_it() {
    let cfg = aqb_services::default_config();
    let mut page = Accounts::new("claude");
    click(&mut page, Action::Add, &cfg);
    page.preserve_draft(&json!({"label":"Work","token":"fixture-private"}));
    inspect(&page, &cfg);
    page.preserve_draft(&json!({"label":"Work","token":""}));
    let Effect::Verify(v) = click(&mut page, Action::TestConn, &cfg) else {
        panic!()
    };
    assert_eq!(v["providers"]["claude"]["token"], "fixture-private");
    inspect(&page, &cfg);
}
fn old() -> Value {
    json!({"providers":{"opencode":{"activeAccount":"go","apiKey":"fixture-private","mode":"go","accounts":[
        {"id":"go","label":"Go","credentials":{"apiKey":"fixture-private","mode":"go","cookie":"old-private","workspaceId":"preserve"}},
        {"id":"zen","label":"Zen","credentials":{"cookie":"private-other","mode":"zen"}}
    ]}}})
}
fn inspect(a: &Accounts, cfg: &Value) {
    for style in Style::ALL {
        for dark in [false, true] {
            let scene = a.scene(Theme::new(style, dark), cfg, &Value::Null);
            assert_eq!(scene.width, 580.);
            assert!(scene.height > 150. && scene.height <= 548.);
            assert!(!format!("{scene:?}").contains("private"));
            for (i, t) in scene.targets.iter().enumerate() {
                let r = t.rect;
                assert!(
                    r.x >= 0. && r.y >= 0. && r.max_x() <= scene.width && r.max_y() <= scene.height,
                    "{}",
                    t.label
                );
                assert!(!t.label.is_empty());
                for other in &scene.targets[i + 1..] {
                    let q = other.rect;
                    assert!(
                        r.x >= q.max_x()
                            || q.x >= r.max_x()
                            || r.y >= q.max_y()
                            || q.y >= r.max_y(),
                        "overlap: {} / {}",
                        t.label,
                        other.label
                    );
                }
                if let Native::Edit {
                    secret: true, text, ..
                } = &t.kind
                {
                    assert!(text.is_empty())
                }
                if let Action::Open(url) = &t.action {
                    assert!(url == "screen-access" || url.starts_with("https://"))
                }
            }
        }
    }
}

#[test]
fn every_auth_mode_fits_all_theme_pairs_without_credentials() {
    let cfg = aqb_services::default_config();
    for id in aqb_services::PROVIDERS {
        let mut a = Accounts::new(id);
        inspect(&a, &cfg);
        click(&mut a, Action::Add, &cfg);
        inspect(&a, &cfg);
        for (mode, _) in choices(id) {
            click(&mut a, op(mode), &cfg);
            inspect(&a, &cfg);
        }
    }
    for id in ["catalog", "demo-agent", ""] {
        inspect(&Accounts::new(id), &cfg)
    }
    let cfg = old();
    let mut a = Accounts::new("opencode");
    inspect(&a, &cfg);
    click(&mut a, Action::Edit("go".into()), &cfg);
    inspect(&a, &cfg);
    click(&mut a, op("zen"), &cfg);
    inspect(&a, &cfg);
}

#[test]
fn saving_requires_one_successful_verification_and_separate_write() {
    let cfg = aqb_services::default_config();
    let mut a = Accounts::new("claude");
    click(&mut a, Action::Add, &cfg);
    assert!(matches!(
        take(&mut a, Action::SaveAccount, &json!({"label":"Work"}), &cfg),
        Effect::Redraw
    ));
    let fields = json!({"label":"Work","token":"private-new"});
    let Effect::Verify(v) = take(&mut a, Action::SaveAccount, &fields, &cfg) else {
        panic!()
    };
    assert_eq!(v["providers"]["claude"]["token"], "private-new");
    assert!(v["providers"].get("deepseek").is_none());
    assert!(matches!(
        click(&mut a, Action::SaveAccount, &cfg),
        Effect::Redraw
    ));
    assert!(matches!(
        a.verified(false, "private-server-error"),
        Effect::Redraw
    ));
    assert!(a.problem);
    inspect(&a, &cfg);
    assert!(matches!(
        click(&mut a, Action::SaveAccount, &cfg),
        Effect::Verify(_)
    ));
    let Effect::Write(op) = a.verified(true, "") else {
        panic!()
    };
    assert_eq!(op["op"], "add");
    assert!(matches!(a.verified(true, ""), Effect::Redraw));
    let new = aqb_services::account_candidate(&cfg, &op).unwrap();
    assert_eq!(new["providers"]["claude"]["token"], "private-new");
    a.written(true, "");
    assert!(a.draft.is_none());
    inspect(&a, &new)
}

#[test]
fn inactive_credentials_preserved_without_submitting_hidden_values() {
    let cfg = old();
    let mut a = Accounts::new("opencode");
    click(&mut a, Action::Edit("go".into()), &cfg);
    take(&mut a, op("zen"), &json!({"apiKey":"new-private"}), &cfg);
    let Effect::Verify(v) = take(
        &mut a,
        Action::SaveAccount,
        &json!({"cookie":"fixture-private2"}),
        &cfg,
    ) else {
        panic!()
    };
    let zen = &v["providers"]["opencode"];
    assert!(zen.get("apiKey").is_none());
    assert_eq!(zen["workspaceId"], "preserve");
    let Effect::Write(op) = a.verified(true, "") else {
        panic!()
    };
    assert_eq!(op["credentials"]["apiKey"], "fixture-private");
    let new = aqb_services::account_candidate(&cfg, &op).unwrap();
    assert_eq!(new["providers"]["opencode"]["mode"], "zen");
    a.written(false, "private-error");
    inspect(&a, &cfg);
    assert!(a.problem)
}

#[test]
fn cancelled_and_stale_forms_do_not_save() {
    let mut cfg = old();
    let mut a = Accounts::new("opencode");
    click(&mut a, Action::Edit("go".into()), &cfg);
    assert!(matches!(
        click(&mut a, Action::SaveAccount, &cfg),
        Effect::Verify(_)
    ));
    click(&mut a, Action::CancelAccount, &cfg);
    assert!(matches!(a.verified(true, ""), Effect::Redraw));
    click(&mut a, Action::Edit("go".into()), &cfg);
    cfg["providers"]["opencode"]["quotaRevision"] = json!("changed");
    assert!(matches!(
        click(&mut a, Action::SaveAccount, &cfg),
        Effect::Redraw
    ));
    assert!(a.problem);
}

#[test]
fn activation_and_delete_require_different_actions() {
    let cfg = old();
    let mut a = Accounts::new("opencode");
    let Effect::Verify(probe) = click(&mut a, Action::Activate("zen".into()), &cfg) else {
        panic!()
    };
    assert!(probe["providers"]["opencode"]["accounts"].is_null());
    assert_eq!(probe["providers"]["opencode"]["cookie"], "private-other");
    assert!(matches!(a.verified(true, ""), Effect::Switch(_)));
    let changed = aqb_services::account_candidate(
        &cfg,
        &json!({"op":"activate","id":"zen","provider":"opencode"}),
    )
    .unwrap();
    assert_eq!(changed["providers"]["opencode"]["activeAccount"], "zen");
    a.written(true, "");
    assert!(matches!(
        click(&mut a, Action::Remove("go".into()), &changed),
        Effect::Redraw
    ));
    inspect(&a, &changed);
    assert!(matches!(
        click(&mut a, Action::Remove("go".into()), &changed),
        Effect::Redraw
    ));
    let Effect::Write(action) = click(&mut a, op("delete"), &changed) else {
        panic!()
    };
    let next = aqb_services::account_candidate(&changed, &action).unwrap();
    assert_eq!(next["providers"]["opencode"]["activeAccount"], "zen");
    assert_eq!(list(&aqb_services::accounts(&next, "opencode")).len(), 1);
}

#[test]
fn changing_trae_region_requires_fresh_credentials() {
    let cfg = json!({"providers":{"trae":{"token":"private-old","userId":"private-uid","deviceId":"private-device","edition":"cn"}}});
    let mut a = Accounts::new("trae");
    click(&mut a, Action::Edit("default".into()), &cfg);
    take(
        &mut a,
        op("sg"),
        &json!({"token":"private-pasted","deviceId":"private-device"}),
        &cfg,
    );
    assert!(matches!(
        click(&mut a, Action::SaveAccount, &cfg),
        Effect::Redraw
    ));
    let Effect::Verify(v) = take(
        &mut a,
        Action::SaveAccount,
        &json!({"token":"private-new"}),
        &cfg,
    ) else {
        panic!()
    };
    assert!(v["providers"]["trae"].get("deviceId").is_none());
    assert_eq!(v["providers"]["trae"]["edition"], "sg")
}

#[test]
fn doubao_quota_edits_leave_all_checkin_receipts_intact() {
    let cfg = json!({"providers":{"doubao":{"cookie":"private-previous"}},"checkin":{"doubao":{"state":"rejected","date":"2026-12-30"},"results":{"trae":"ok","workbuddy":"ok"}}});
    let mut a = Accounts::new("doubao");
    let no_claim_text = |a: &Accounts, cfg: &Value| {
        let scene = card_scene(a, cfg);
        assert!(!scene
            .paint
            .iter()
            .any(|p| matches!(p,Paint::Text(_,s,..) if s.contains("签到"))));
    };
    no_claim_text(&a, &aqb_services::default_config());
    no_claim_text(&a, &cfg);
    inspect(&a, &cfg);
    click(&mut a, Action::Add, &cfg);
    no_claim_text(&a, &cfg);
    assert!(matches!(
        take(
            &mut a,
            Action::SaveAccount,
            &json!({"cookie":"private-new"}),
            &cfg
        ),
        Effect::Verify(_)
    ));
    let Effect::Write(op1) = a.verified(true, "") else {
        panic!()
    };
    let next = aqb_services::validate_settings(&cfg, &op1["changes"]).unwrap();
    assert_eq!(next["checkin"], cfg["checkin"]);
    assert_ne!(
        next["providers"]["doubao"]["quotaRevision"],
        cfg["providers"]["doubao"]["quotaRevision"]
    );
    a.written(true, "");
    click(&mut a, Action::Remove("default".into()), &next);
    no_claim_text(&a, &next);
    let Effect::Write(del) = click(&mut a, op("delete"), &next) else {
        panic!()
    };
    assert_eq!(del["changes"]["providers.doubao.cookie"], "");
    let removed = aqb_services::validate_settings(&next, &del["changes"]).unwrap();
    assert_eq!(removed["checkin"], cfg["checkin"]);
    assert!(aqb_services::needs_doubao_reader(&removed));
}
#[test]
fn opt_in_and_account_pagination() {
    let mut cfg = old();
    let rows = cfg["providers"]["opencode"]["accounts"]
        .as_array_mut()
        .unwrap();
    for i in 0..12 {
        rows.push(json!({"id":format!("a{i}"),"label":format!("item{i}"),"credentials":{"cookie":"private"}}))
    }
    let mut a = Accounts::new("opencode");
    inspect(&a, &cfg);
    click(&mut a, Action::Page(1), &cfg);
    inspect(&a, &cfg);
    let Effect::Write(cost) = click(&mut a, op("cost"), &cfg) else {
        panic!()
    };
    assert_eq!(cost["changes"]["providers.opencode.costEnabled"], false);
    let mut b = Accounts::new("codex");
    click(&mut b, Action::Add, &cfg);
    let Effect::Verify(v) = take(&mut b, Action::TestConn, &json!({}), &cfg) else {
        panic!()
    };
    assert_eq!(v["providers"]["codex"]["useLocalLogin"], true);
    assert!(matches!(b.verified(true, ""), Effect::Redraw));
}

#[test]
fn changing_account_count_clamps_navigation_and_retries_stay_available() {
    let mut cfg = old();
    let a = &mut Accounts::new("opencode");
    click(a, Action::Page(1), &cfg);
    assert!(matches!(a.page, ListPage::Number(0)));
    for i in 0..9 {
        cfg["providers"]["opencode"]["accounts"]
            .as_array_mut()
            .unwrap()
            .push(
                json!({"id":format!("entry{i}"),"label":"测试","credentials":{"apiKey":"private"}}),
            );
    }
    click(a, Action::Page(2), &cfg);
    assert!(matches!(a.page, ListPage::Number(2)));
    cfg["providers"]["opencode"]["accounts"]
        .as_array_mut()
        .unwrap()
        .pop();
    click(a, Action::Page(-1), &cfg);
    assert!(matches!(a.page, ListPage::Number(0)));
    click(a, Action::Add, &cfg);
    click(a, Action::SaveAccount, &cfg);
    let scene = a.scene(Theme::new(Style::ALL[0], true), &cfg, &Value::Null);
    assert!(scene
        .targets
        .iter()
        .any(|t| t.action == Action::TestConn && t.enabled));
    assert!(scene
        .targets
        .iter()
        .any(|t| t.action == Action::SaveAccount && t.enabled));
    inspect(a, &cfg);
}

#[test]
fn cancelled_failed_or_repeated_switch_never_writes() {
    let cfg = old();
    let mut a = Accounts::new("opencode");
    let action = Action::Activate("zen".into());
    for cancel in [true, false] {
        assert!(matches!(
            click(&mut a, action.clone(), &cfg),
            Effect::Verify(_)
        ));
        let in_progress = a.scene(Theme::new(Style::Forest, false), &cfg, &Value::Null);
        assert_eq!(
            in_progress
                .targets
                .iter()
                .filter(|t| t.enabled)
                .map(|t| &t.action)
                .collect::<Vec<_>>(),
            [&Action::CancelAccount]
        );
        assert!(matches!(
            click(&mut a, action.clone(), &cfg),
            Effect::Redraw
        ));
        if cancel {
            click(&mut a, Action::CancelAccount, &cfg);
        }
        assert!(matches!(
            a.verified(cancel, "fixture-private"),
            Effect::Redraw
        ));
        assert!(matches!(a.verified(true, ""), Effect::Redraw));
        assert_eq!(a.problem, !cancel);
        inspect(&a, &cfg);
    }
}

#[test]
fn empty_legacy_account_set_requires_explicit_connection() {
    for id in ["trae", "workbuddy"] {
        let mut a = Accounts::new(id);
        let mut cfg = aqb_services::default_config();
        cfg["providers"][id]["accounts"] = json!([]);
        cfg["providers"][id]["activeAccount"] = json!("");
        assert!(!aqb_services::installed_client(id, &cfg["providers"][id]));
        let visible = |a: &Accounts, cfg: &Value| {
            a.scene(Theme::new(Style::Forest, false), cfg, &Value::Null)
                .targets
                .iter()
                .any(|t| t.label == "使用本机客户端")
        };
        assert!(visible(&a, &cfg));
        assert!(matches!(
            click(&mut a, op("client"), &cfg),
            Effect::Write(_)
        ));
        let next = aqb_services::validate_settings(
            &cfg,
            &json!({(format!("providers.{id}.clientMode")):"installed"}),
        )
        .unwrap();
        assert!(aqb_services::installed_client(id, &next["providers"][id]));
        for bad in [json!({}), json!("wrong"), json!([{"id":"stored"}])] {
            cfg["providers"][id]["accounts"] = bad;
            assert!(!visible(&Accounts::new(id), &cfg));
        }
    }
}

#[test]
fn removing_current_cannot_silently_select_an_unverified_wallet() {
    let cfg = old();
    let op = json!({"op":"remove","provider":"opencode","id":"go"});
    assert!(aqb_services::account_candidate(&cfg, &op).is_err());
    let mut page = Accounts::new("opencode");
    click(&mut page, Action::Remove("go".into()), &cfg);
    assert!(page.deleting.is_none());
    assert!(page.notice.contains("先切换"));
    assert!(matches!(
        click(&mut page, Action::AccountOp("delete".into()), &cfg),
        Effect::Redraw
    ));
    assert!(page.pending.is_none());
    inspect(&page, &cfg);
}
