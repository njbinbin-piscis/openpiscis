//! Gateway pipeline regression tests (P1 Step4 / IM1+IM3).
//!
//! Uses an in-process mock [`Channel`] to verify:
//!   * IM3 — `GatewayManager::send` retries transient failures and
//!     succeeds on a later attempt instead of dropping the message.
//!   * IM3 — retries are bounded (all attempts fail → error, no hang).
//!   * IM1 — `im_notification_for_event` only fires for human-relevant
//!     pool events (done / needs_review / coordinator timeout).

use piscis_desktop_lib::gateway::{
    Channel, ChannelStatus, GatewayManager, InboundMessage, OutboundMessage,
};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc;

/// Mock channel that fails the first `failures` sends, then succeeds.
struct FlakyChannel {
    /// Remaining failures before send starts succeeding.
    failures: Arc<AtomicU32>,
    /// Total send() invocations (successes + failures).
    calls: Arc<AtomicU32>,
    status: ChannelStatus,
}

#[async_trait::async_trait]
impl Channel for FlakyChannel {
    fn name(&self) -> &str {
        "mock"
    }
    async fn connect(&mut self) -> anyhow::Result<()> {
        self.status = ChannelStatus::Connected;
        Ok(())
    }
    async fn disconnect(&mut self) -> anyhow::Result<()> {
        self.status = ChannelStatus::Disconnected;
        Ok(())
    }
    async fn send(&self, _msg: &OutboundMessage) -> anyhow::Result<()> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let should_fail = self.failures.load(Ordering::SeqCst) > 0;
        if should_fail {
            self.failures.fetch_sub(1, Ordering::SeqCst);
            anyhow::bail!("transient network error")
        }
        Ok(())
    }
    async fn listen(&self, _tx: mpsc::Sender<InboundMessage>) -> anyhow::Result<()> {
        // Never resolves; tests don't exercise listen.
        std::future::pending().await
    }
    fn status(&self) -> ChannelStatus {
        self.status.clone()
    }
}

fn outbound() -> OutboundMessage {
    OutboundMessage {
        channel: "mock".to_string(),
        recipient: "u1".to_string(),
        content: "hello".to_string(),
        reply_to: None,
        media: None,
        routing_state: None,
    }
}

#[tokio::test]
async fn send_retries_transient_failure() {
    let manager = GatewayManager::new();
    let failures = Arc::new(AtomicU32::new(2));
    let calls = Arc::new(AtomicU32::new(0));
    manager
        .register_channel(Box::new(FlakyChannel {
            failures: failures.clone(),
            calls: calls.clone(),
            status: ChannelStatus::Connected,
        }))
        .await;

    // First two attempts fail, third succeeds — must end Ok.
    manager
        .send(&outbound())
        .await
        .expect("retry should succeed");
    assert_eq!(calls.load(Ordering::SeqCst), 3, "should consume 3 attempts");
    assert_eq!(failures.load(Ordering::SeqCst), 0, "both failures consumed");
}

#[tokio::test]
async fn send_gives_up_after_budget() {
    let manager = GatewayManager::new();
    let failures = Arc::new(AtomicU32::new(u32::MAX)); // always fails
    let calls = Arc::new(AtomicU32::new(0));
    manager
        .register_channel(Box::new(FlakyChannel {
            failures,
            calls: calls.clone(),
            status: ChannelStatus::Connected,
        }))
        .await;

    let result = manager.send(&outbound()).await;
    assert!(result.is_err(), "must surface error after retry budget");
    assert_eq!(
        calls.load(Ordering::SeqCst),
        3,
        "retry budget must be bounded at 3 attempts"
    );
    let msg = format!("{:?}", result.unwrap_err());
    assert!(msg.contains("transient network error"), "unexpected: {msg}");
}

#[tokio::test]
async fn send_unknown_channel_fails_fast() {
    let manager = GatewayManager::new();
    let mut msg = outbound();
    msg.channel = "nope".to_string();
    let err = manager.send(&msg).await.unwrap_err().to_string();
    assert!(err.contains("not found"), "unexpected: {err}");
}

/// IM1 decision function: which pool events produce an IM notification.
#[test]
fn im_notification_only_for_human_relevant_events() {
    use piscis_core::host::{PoolEvent, TodoChangeAction, TodoSnapshot};

    let todo = |status: &str| TodoSnapshot {
        id: "t1".into(),
        owner_id: "koi-a".into(),
        title: "Implement X".into(),
        description: String::new(),
        status: status.into(),
        priority: "medium".into(),
        assigned_by: "piscis".into(),
        pool_session_id: Some("p1".into()),
        claimed_by: None,
        depends_on: None,
        git_branch: None,
        integration_status: None,
        blocked_reason: None,
        result_message_id: None,
        source_type: "manual".into(),
        task_timeout_secs: 0,
    };

    // done → notify
    let done = PoolEvent::TodoChanged {
        pool_id: "p1".into(),
        action: TodoChangeAction::Completed,
        todo: todo("done"),
    };
    assert!(piscis_desktop_lib::host::im_notification_for_event(&done).is_some());

    // needs_review (via Updated) → notify
    let review = PoolEvent::TodoChanged {
        pool_id: "p1".into(),
        action: TodoChangeAction::Updated,
        todo: todo("needs_review"),
    };
    assert!(piscis_desktop_lib::host::im_notification_for_event(&review).is_some());

    // routine in_progress update → silent
    let routine = PoolEvent::TodoChanged {
        pool_id: "p1".into(),
        action: TodoChangeAction::Updated,
        todo: todo("in_progress"),
    };
    assert!(piscis_desktop_lib::host::im_notification_for_event(&routine).is_none());

    // created → silent (too noisy)
    let created = PoolEvent::TodoChanged {
        pool_id: "p1".into(),
        action: TodoChangeAction::Created,
        todo: todo("todo"),
    };
    assert!(piscis_desktop_lib::host::im_notification_for_event(&created).is_none());

    // unrelated event → silent
    let idle = PoolEvent::CoordinatorIdle {
        pool_id: "p1".into(),
    };
    assert!(piscis_desktop_lib::host::im_notification_for_event(&idle).is_none());
}
