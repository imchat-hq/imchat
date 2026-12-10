//! 路由级集成测试（tower oneshot + 演示邮箱）
//!
//! 覆盖：鉴权、文件夹/未读、列表/搜索、读取已读、发送校验与落箱、删除、用户隔离。

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use common::config::MailSettings;
use http_body_util::BodyExt;
use mail_service::demo::DemoProvider;
use mail_service::routes;
use mail_service::AppState;
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;
use uuid::Uuid;

thread_local! {
    /// 每个测试线程独立邮箱（测试并行隔离；同线程内多次 call 共享状态）
    static PROVIDER: Arc<DemoProvider> = Arc::new(DemoProvider::new());
}

fn app() -> axum::Router {
    let state = AppState {
        provider: PROVIDER.with(|v| v.clone()),
        settings: Arc::new(MailSettings::default()),
        accounts: None,
        folders: None,
        file_url: String::new(),
        jwt: Arc::new(MailSettings::default().jwt),
    };
    routes::router(state)
}

fn token_for(user: Uuid, username: &str) -> String {
    common::jwt::issue(&MailSettings::default().jwt, username, "测试部", &[], user)
        .map(|(t, _)| t)
        .unwrap()
}

fn admin_token_for(user: Uuid) -> String {
    common::jwt::issue(
        &MailSettings::default().jwt,
        "admin",
        "管理部",
        &["admin".to_string()],
        user,
    )
    .map(|(t, _)| t)
    .unwrap()
}

async fn call(
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: impl Into<Option<Value>>,
) -> (StatusCode, Value) {
    let body: Option<Value> = body.into();
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    let has_body = body.is_some();
    let payload = body
        .map(|b| Body::from(serde_json::to_vec(&b).unwrap()))
        .unwrap_or_else(|| Body::empty());
    if has_body {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    let resp = app().oneshot(builder.body(payload).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

#[tokio::test]
async fn unauthenticated_rejected() {
    let (status, body) = call("GET", "/api/v1/mail/folders", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["code"], 1006);
}

#[tokio::test]
async fn folders_and_seed_inbox() {
    let u = Uuid::new_v4();
    let t = token_for(u, "zhangming");

    let (status, body) = call("GET", "/api/v1/mail/folders", Some(&t), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["mode"], "demo");
    assert_eq!(body["folders"][0]["id"], "inbox");
    assert_eq!(body["folders"][0]["unread"], 2); // 种子 2 封未读
    assert_eq!(body["folders"][1]["id"], "sent");

    let (status, list) = call("GET", "/api/v1/mail/messages", Some(&t), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["total"], 3);
    assert!(list["messages"][0]["subject"].is_string());

    // 读取 → 未读减一
    let id = list["messages"][0]["id"].as_str().unwrap();
    let (status, msg) = call(
        "GET",
        &format!("/api/v1/mail/messages/{id}"),
        Some(&t),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(msg["read"], true);
    let (_, folders) = call("GET", "/api/v1/mail/folders", Some(&t), None).await;
    assert_eq!(folders["folders"][0]["unread"], 1);
}

#[tokio::test]
async fn search_and_folder_filter() {
    let u = Uuid::new_v4();
    let t = token_for(u, "zhangming");

    let (_, hits) = call("GET", "/api/v1/mail/messages?q=考勤", Some(&t), None).await;
    assert_eq!(hits["total"], 1);

    let (_, sent_empty) = call("GET", "/api/v1/mail/messages?folder=sent", Some(&t), None).await;
    assert_eq!(sent_empty["total"], 0);

    let (status, _) = call("GET", "/api/v1/mail/messages?folder=nope", Some(&t), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn send_validation_and_delivery() {
    let u = Uuid::new_v4();
    let t = token_for(u, "zhangming");

    // 缺收件人
    let (status, _) = call(
        "POST",
        "/api/v1/mail/messages",
        Some(&t),
        Some(json!({"to": [], "subject": "s", "body": "b"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 非法地址
    let (status, _) = call(
        "POST",
        "/api/v1/mail/messages",
        Some(&t),
        Some(json!({"to": [{"addr": "not-an-email"}], "subject": "s", "body": "b"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 空主题
    let (status, _) = call(
        "POST",
        "/api/v1/mail/messages",
        Some(&t),
        Some(json!({"to": [{"addr": "a@b.com"}], "subject": "  ", "body": "b"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 正常发送 → 发件箱
    let (status, sent) = call(
        "POST",
        "/api/v1/mail/messages",
        Some(&t),
        Some(json!({
            "to": [{"name": "王芳", "addr": "wangfang@eim.demo"}],
            "subject": "  会议提醒  ",
            "body": "下午三点会议室见",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sent["folder"], "sent");
    assert_eq!(sent["subject"], "会议提醒"); // trim
    assert_eq!(sent["from"]["addr"], "zhangming@eim.demo");

    let (_, sent_list) = call("GET", "/api/v1/mail/messages?folder=sent", Some(&t), None).await;
    assert_eq!(sent_list["total"], 1);
}

#[tokio::test]
async fn delete_and_isolation() {
    let u1 = Uuid::new_v4();
    let u2 = Uuid::new_v4();
    let t1 = token_for(u1, "zhangming");
    let t2 = token_for(u2, "wangfang");

    // 各自种子独立
    let (_, l1) = call("GET", "/api/v1/mail/messages", Some(&t1), None).await;
    let (_, l2) = call("GET", "/api/v1/mail/messages", Some(&t2), None).await;
    assert_eq!(l1["total"], 3);
    assert_eq!(l2["total"], 3);

    // u1 删自己的
    let id = l1["messages"][0]["id"].as_str().unwrap().to_string();
    let (status, _) = call(
        "DELETE",
        &format!("/api/v1/mail/messages/{id}"),
        Some(&t1),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, l1b) = call("GET", "/api/v1/mail/messages", Some(&t1), None).await;
    assert_eq!(l1b["total"], 2);

    // u2 不能删/读 u1 的邮件（404）
    let (status, _) = call(
        "GET",
        &format!("/api/v1/mail/messages/{id}"),
        Some(&t2),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(
        "DELETE",
        &format!("/api/v1/mail/messages/{id}"),
        Some(&t2),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// 星标：走 `\Flagged`，列表摘要与详情都要反映（刷新后仍一致）
#[tokio::test]
async fn flag_marks_and_unmarks() {
    let u = Uuid::new_v4();
    let t = token_for(u, "zhangming");

    let (_, list) = call("GET", "/api/v1/mail/messages", Some(&t), None).await;
    let id = list["messages"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(list["messages"][0]["flagged"], false);

    let (status, body) = call(
        "POST",
        &format!("/api/v1/mail/messages/{id}/flag"),
        Some(&t),
        Some(json!({"flagged": true})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["flagged"], true);

    // 列表与详情都能读到星标（不依赖前端本地状态）
    let (_, list2) = call("GET", "/api/v1/mail/messages", Some(&t), None).await;
    let row = list2["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == id.as_str())
        .cloned()
        .unwrap();
    assert_eq!(row["flagged"], true);
    let (_, msg) = call(
        "GET",
        &format!("/api/v1/mail/messages/{id}"),
        Some(&t),
        None,
    )
    .await;
    assert_eq!(msg["flagged"], true);

    // 取消星标
    let (status, _) = call(
        "POST",
        &format!("/api/v1/mail/messages/{id}/flag"),
        Some(&t),
        Some(json!({"flagged": false})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, list3) = call("GET", "/api/v1/mail/messages", Some(&t), None).await;
    let row = list3["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == id.as_str())
        .cloned()
        .unwrap();
    assert_eq!(row["flagged"], false);
}

/// 回收站：移入后收件箱消失、回收站可见；还原回收件箱
#[tokio::test]
async fn move_to_trash_and_restore() {
    let u = Uuid::new_v4();
    let t = token_for(u, "zhangming");

    let (_, list) = call("GET", "/api/v1/mail/messages", Some(&t), None).await;
    let id = list["messages"][0]["id"].as_str().unwrap().to_string();

    let (status, body) = call(
        "POST",
        &format!("/api/v1/mail/messages/{id}/move"),
        Some(&t),
        Some(json!({"folder": "trash"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["folder"], "trash");
    assert_eq!(body["mode"], "server");

    let (_, inbox) = call("GET", "/api/v1/mail/messages", Some(&t), None).await;
    assert_eq!(inbox["total"], 2);
    let (_, trash) = call("GET", "/api/v1/mail/messages?folder=trash", Some(&t), None).await;
    assert_eq!(trash["total"], 1);
    assert_eq!(trash["messages"][0]["id"], id.as_str());

    // 还原：回收站清空，收件箱恢复 3 封
    let (status, body) = call(
        "POST",
        &format!("/api/v1/mail/messages/{id}/move"),
        Some(&t),
        Some(json!({"folder": "inbox"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["folder"], "inbox");
    let (_, inbox2) = call("GET", "/api/v1/mail/messages", Some(&t), None).await;
    assert_eq!(inbox2["total"], 3);
    let (_, trash2) = call("GET", "/api/v1/mail/messages?folder=trash", Some(&t), None).await;
    assert_eq!(trash2["total"], 0);
}

/// 归档：演示邮箱无归档文件夹，但内存实现可以承载；文件夹 id 校验要严格
#[tokio::test]
async fn move_to_archive_and_validate_folder() {
    let u = Uuid::new_v4();
    let t = token_for(u, "zhangming");

    let (_, list) = call("GET", "/api/v1/mail/messages", Some(&t), None).await;
    let id = list["messages"][0]["id"].as_str().unwrap().to_string();

    let (status, body) = call(
        "POST",
        &format!("/api/v1/mail/messages/{id}/move"),
        Some(&t),
        Some(json!({"folder": "archive"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["folder"], "archive");

    let (_, archived) = call(
        "GET",
        "/api/v1/mail/messages?folder=archive",
        Some(&t),
        None,
    )
    .await;
    assert_eq!(archived["total"], 1);

    // 非法目标文件夹 → 400
    let (status, _) = call(
        "POST",
        &format!("/api/v1/mail/messages/{id}/move"),
        Some(&t),
        Some(json!({"folder": "nope"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

/// 归档三处一致：从收件箱移除、归档视图出现且带 archived 标记、还原后回收件箱
#[tokio::test]
async fn archive_removes_from_inbox_and_restores() {
    let u = Uuid::new_v4();
    let t = token_for(u, "zhangming");

    let (_, inbox) = call("GET", "/api/v1/mail/messages", Some(&t), None).await;
    let total_before = inbox["total"].as_u64().unwrap();
    let id = inbox["messages"][0]["id"].as_str().unwrap().to_string();
    let key = inbox["messages"][0]["key"].as_str().unwrap().to_string();

    // 归档 → 真移动到服务器 Archive
    let (status, body) = call(
        "POST",
        &format!("/api/v1/mail/messages/{id}/move"),
        Some(&t),
        Some(json!({"folder": "archive"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["mode"], "server");

    // 收件箱少一封
    let (_, inbox2) = call("GET", "/api/v1/mail/messages", Some(&t), None).await;
    assert_eq!(inbox2["total"].as_u64().unwrap(), total_before - 1);
    assert!(inbox2["messages"]
        .as_array()
        .unwrap()
        .iter()
        .all(|m| m["id"] != id.as_str()));

    // 归档视图有它，且带 archived 标记与稳定 key
    let (_, arch) = call(
        "GET",
        "/api/v1/mail/messages?folder=archive",
        Some(&t),
        None,
    )
    .await;
    assert_eq!(arch["total"], 1);
    assert_eq!(arch["messages"][0]["archived"], true);
    assert_eq!(arch["messages"][0]["key"], key);
    let arch_id = arch["messages"][0]["id"].as_str().unwrap().to_string();

    // 还原 → 回收件箱
    let (status, body) = call(
        "POST",
        &format!("/api/v1/mail/messages/{arch_id}/move"),
        Some(&t),
        Some(json!({"folder": "inbox"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["folder"], "inbox");
    let (_, inbox3) = call("GET", "/api/v1/mail/messages", Some(&t), None).await;
    assert_eq!(inbox3["total"].as_u64().unwrap(), total_before);
    let (_, arch2) = call(
        "GET",
        "/api/v1/mail/messages?folder=archive",
        Some(&t),
        None,
    )
    .await;
    assert_eq!(arch2["total"], 0);
}

/// 星标/移动都不能跨用户操作（id 属于别人 → 404）
#[tokio::test]
async fn flag_and_move_are_user_scoped() {
    let u1 = Uuid::new_v4();
    let u2 = Uuid::new_v4();
    let t1 = token_for(u1, "zhangming");
    let t2 = token_for(u2, "wangfang");

    let (_, l1) = call("GET", "/api/v1/mail/messages", Some(&t1), None).await;
    let id = l1["messages"][0]["id"].as_str().unwrap().to_string();

    let (status, _) = call(
        "POST",
        &format!("/api/v1/mail/messages/{id}/flag"),
        Some(&t2),
        Some(json!({"flagged": true})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = call(
        "POST",
        &format!("/api/v1/mail/messages/{id}/move"),
        Some(&t2),
        Some(json!({"folder": "trash"})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// 能力接口：演示邮箱有回收站文件夹、没有归档文件夹，据此决定功能归属
#[tokio::test]
async fn capabilities_reflect_folder_roles() {
    let u = Uuid::new_v4();
    let t = token_for(u, "zhangming");

    let (status, body) = call("GET", "/api/v1/mail/capabilities", Some(&t), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["flagged"], true);
    assert_eq!(body["trash"], "server");
    // 演示邮箱有归档文件夹 → 归档落服务器
    assert_eq!(body["archive"], "server");
    assert_eq!(body["labels"], "imchat");
    assert_eq!(body["can_move"], true);
    assert_eq!(body["folders"]["drafts"], "Drafts");
    assert_eq!(body["folders"]["trash"], "Trash");
    assert_eq!(body["folders"]["archive"], "Archive");
    assert!(body["listed"]
        .as_array()
        .is_some_and(|v| v.iter().any(|x| x == "INBOX")));
}

/// 管理端文件夹映射：必须 admin 角色；演示模式（无库）返回 503 而不是 500
#[tokio::test]
async fn admin_folder_api_requires_admin_and_database() {
    let target = Uuid::new_v4();
    let uri = format!("/api/v1/admin/mail/accounts/{target}/folders");

    // 普通用户：403
    let t_user = token_for(Uuid::new_v4(), "zhangming");
    let (status, body) = call("GET", &uri, Some(&t_user), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["code"], 1007);

    // 管理员但演示模式无数据库：503 + 明确业务码
    let t_admin = admin_token_for(Uuid::new_v4());
    let (status, body) = call("GET", &uri, Some(&t_admin), None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["code"], 5007);
}

/// 标签：存储依赖数据库（管理员配置库），演示模式必须返回 503 而非 500
#[tokio::test]
async fn label_api_requires_database() {
    let t = token_for(Uuid::new_v4(), "zhangming");

    let (status, body) = call("GET", "/api/v1/mail/labels", Some(&t), None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["code"], 5007);

    let (status, body) = call(
        "POST",
        "/api/v1/mail/labels",
        Some(&t),
        Some(json!({ "name": "待办", "tone": "olive" })),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["code"], 5007);

    let (status, body) = call(
        "DELETE",
        "/api/v1/mail/labels/%E5%BE%85%E5%8A%9E",
        Some(&t),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["code"], 5007);
}
