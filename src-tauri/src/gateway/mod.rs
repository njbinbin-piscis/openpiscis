pub mod dingtalk;
pub mod discord;
pub mod feishu;
pub mod matrix;
pub mod slack;
pub mod teams;
pub mod telegram;
pub mod webhook;
pub mod wechat;
pub mod wecom;

use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::{mpsc, Mutex, RwLock};
use tracing::{info, warn};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InboundMessage {
    pub id: String,
    pub channel: String,
    pub sender: String,
    pub sender_name: Option<String>,
    pub content: String,
    pub reply_target: String,
    #[serde(default)]
    pub conversation_key: Option<String>,
    pub is_group: bool,
    pub group_name: Option<String>,
    pub timestamp: u64,
    pub media: Option<MediaAttachment>,
    #[serde(default)]
    pub routing_state: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutboundMessage {
    pub channel: String,
    pub recipient: String,
    pub content: String,
    pub reply_to: Option<String>,
    pub media: Option<MediaAttachment>,
    #[serde(default)]
    pub routing_state: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaAttachment {
    pub media_type: String,
    pub url: Option<String>,
    pub data: Option<Vec<u8>>,
    pub filename: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ChannelStatus {
    Disconnected,
    Connecting,
    Connected,
    Error(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelInfo {
    pub name: String,
    pub status: ChannelStatus,
    pub connected_at: Option<u64>,
}

#[async_trait]
pub trait Channel: Send + Sync {
    fn name(&self) -> &str;
    async fn connect(&mut self) -> Result<()>;
    async fn disconnect(&mut self) -> Result<()>;
    async fn send(&self, msg: &OutboundMessage) -> Result<()>;
    async fn listen(&self, tx: mpsc::Sender<InboundMessage>) -> Result<()>;
    fn status(&self) -> ChannelStatus;
    async fn health_check(&self) -> bool {
        true
    }
    /// Signal the listen() loop to stop without acquiring a write lock.
    /// Called by stop_all() to avoid deadlock (listen holds read lock indefinitely).
    fn request_shutdown(&self) {}
}

// Use RwLock so listen() (read) and send() (read) can run concurrently.
// connect()/disconnect() take a write lock.
type SharedChannel = Arc<RwLock<Box<dyn Channel>>>;
type ChannelMap = HashMap<String, SharedChannel>;

/// Resolves when the health checker sets `flag`, consuming it so the next
/// supervisor iteration starts fresh instead of hot-looping on a stale
/// restart request.
async fn wait_for_restart(flag: &AtomicBool) {
    loop {
        if flag.swap(false, Ordering::Relaxed) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
}

pub struct GatewayManager {
    channels: RwLock<ChannelMap>,
    inbound_tx: mpsc::Sender<InboundMessage>,
    inbound_rx: Mutex<Option<mpsc::Receiver<InboundMessage>>>,
}

impl InboundMessage {
    pub fn effective_conversation_key(&self) -> String {
        self.conversation_key
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                if self.reply_target.trim().is_empty() {
                    self.sender.clone()
                } else {
                    self.reply_target.clone()
                }
            })
    }

    pub fn binding_key(&self) -> String {
        format!("{}::{}", self.channel, self.effective_conversation_key())
    }
}

impl Default for GatewayManager {
    fn default() -> Self {
        Self::new()
    }
}

impl GatewayManager {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel(256);
        Self {
            channels: RwLock::new(HashMap::new()),
            inbound_tx: tx,
            inbound_rx: Mutex::new(Some(rx)),
        }
    }

    pub async fn register_channel(&self, channel: Box<dyn Channel>) {
        let name = channel.name().to_string();
        info!("Registering gateway channel: {}", name);
        self.channels
            .write()
            .await
            .insert(name, Arc::new(RwLock::new(channel)));
    }

    pub async fn start_all(&self) -> Result<()> {
        let channels = self.channels.read().await;
        // IM4: per-channel restart signal. The health checker sets it when a
        // channel stops responding; the supervisor's select! cancels the
        // in-flight listen() and runs the normal reconnect path instead of
        // only logging a warning while the channel stays dead.
        let mut restart_flags: HashMap<String, Arc<AtomicBool>> = HashMap::new();
        for (name, channel) in channels.iter() {
            {
                let mut ch = channel.write().await;
                // Skip channels that are already connected (idempotent)
                if ch.status() == ChannelStatus::Connected {
                    info!("Channel '{}' already connected, skipping", name);
                    continue;
                }
                if let Err(e) = ch.connect().await {
                    warn!("Failed to connect channel '{}': {}", name, e);
                    continue;
                }
            } // write lock released here before spawning listen task

            let restart = Arc::new(AtomicBool::new(false));
            restart_flags.insert(name.clone(), restart.clone());
            let tx = self.inbound_tx.clone();
            let ch_arc = channel.clone();
            let channel_name = name.clone();
            // Spawn a supervised listen task with auto-reconnect.
            // listen() and send() both use read locks so they can run concurrently.
            // connect()/disconnect() use write locks for exclusive access.
            tokio::spawn(async move {
                let mut backoff_secs = 1u64;
                const MAX_BACKOFF: u64 = 60;
                loop {
                    // listen() holds a read lock — concurrent with send() which also read-locks.
                    // The health checker can cancel a wedged listen via `restart` (IM4).
                    let result = {
                        let ch = ch_arc.read().await;
                        tokio::select! {
                            biased;
                            r = ch.listen(tx.clone()) => r,
                            _ = wait_for_restart(&restart) => Err(anyhow::anyhow!(
                                "restart requested by health check"
                            )),
                        }
                    };
                    match result {
                        Ok(()) => {
                            // Normal exit means disconnect() was called — do NOT reconnect
                            info!(
                                "Channel '{}' listener stopped (disconnect requested)",
                                channel_name
                            );
                            return;
                        }
                        Err(e) => {
                            warn!(
                                "Channel '{}' listen error: {} — reconnecting in {}s",
                                channel_name, e, backoff_secs
                            );
                        }
                    }
                    // Only reach here on error — reconnect with exponential backoff
                    tokio::time::sleep(std::time::Duration::from_secs(backoff_secs)).await;
                    {
                        let mut ch = ch_arc.write().await;
                        // Don't reconnect if disconnect was called during the sleep
                        if ch.status() == ChannelStatus::Disconnected {
                            info!(
                                "Channel '{}' was disconnected during backoff, not reconnecting",
                                channel_name
                            );
                            return;
                        }
                        match ch.connect().await {
                            Ok(_) => {
                                info!("Channel '{}' reconnected successfully", channel_name);
                                backoff_secs = 1;
                            }
                            Err(e) => {
                                warn!("Channel '{}' reconnect failed: {}", channel_name, e);
                                backoff_secs = (backoff_secs * 2).min(MAX_BACKOFF);
                            }
                        }
                    }
                }
            });
            info!("Channel '{}' started with auto-reconnect", name);
        }

        // Spawn periodic health checker (IM4): a failing channel now trips the
        // per-channel restart flag, which cancels the wedged listen() and runs
        // the supervised reconnect path instead of only logging.
        let channels_for_health = self.channels.read().await.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(120)).await;
                for (name, ch_arc) in &channels_for_health {
                    let healthy = {
                        let ch = ch_arc.read().await;
                        let healthy = ch.health_check().await;
                        if !healthy {
                            warn!(
                                "Channel '{}' health check failed (status={:?}) — requesting restart",
                                name,
                                ch.status()
                            );
                        }
                        healthy
                    };
                    if !healthy {
                        if let Some(flag) = restart_flags.get(name) {
                            flag.store(true, Ordering::Relaxed);
                        }
                    }
                }
            }
        });

        Ok(())
    }

    pub async fn stop_all(&self) -> Result<()> {
        let channels = self.channels.read().await;
        for (name, channel) in channels.iter() {
            // Step 1: signal shutdown via read lock (non-blocking, won't deadlock with listen)
            {
                let ch = channel.read().await;
                ch.request_shutdown();
                info!("Requested shutdown for channel '{}'", name);
            }
            // Step 2: update status via write lock — listen() will have exited within ~2s
            // Use a short timeout to avoid blocking forever if listen is stuck
            match tokio::time::timeout(std::time::Duration::from_secs(5), channel.write()).await {
                Ok(mut ch) => {
                    if let Err(e) = ch.disconnect().await {
                        warn!("Failed to disconnect channel '{}': {}", name, e);
                    }
                }
                Err(_) => {
                    warn!(
                        "Timeout waiting for write lock on channel '{}' during stop_all",
                        name
                    );
                }
            }
        }
        Ok(())
    }

    /// Send with a small retry budget (IM3). Transient network failures and
    /// brief gateway outages used to drop the message on the floor — the
    /// only retry in the codebase was wechat's CDN upload. Two retries with
    /// 1s/3s backoff cover blips without duplicating on hard errors more
    /// than once.
    pub async fn send(&self, msg: &OutboundMessage) -> Result<()> {
        const ATTEMPTS: u32 = 3;
        let mut last_err = None;
        for attempt in 0..ATTEMPTS {
            if attempt > 0 {
                let backoff = if attempt == 1 { 1 } else { 3 };
                tokio::time::sleep(std::time::Duration::from_secs(backoff)).await;
            }
            let result = {
                let channels = self.channels.read().await;
                match channels.get(&msg.channel) {
                    Some(channel) => {
                        let ch = channel.read().await;
                        ch.send(msg).await
                    }
                    None => return Err(anyhow::anyhow!("Channel '{}' not found", msg.channel)),
                }
            };
            match result {
                Ok(()) => return Ok(()),
                Err(e) => {
                    warn!(
                        "gateway send to '{}' attempt {}/{} failed: {}",
                        msg.channel,
                        attempt + 1,
                        ATTEMPTS,
                        e
                    );
                    last_err = Some(e);
                }
            }
        }
        Err(last_err.unwrap_or_else(|| anyhow::anyhow!("gateway send failed")))
    }

    pub async fn take_receiver(&self) -> Option<mpsc::Receiver<InboundMessage>> {
        self.inbound_rx.lock().await.take()
    }

    pub async fn list_channels(&self) -> Vec<ChannelInfo> {
        let channels = self.channels.read().await;
        let mut infos = Vec::new();
        for channel in channels.values() {
            let ch = channel.read().await;
            infos.push(ChannelInfo {
                name: ch.name().to_string(),
                status: ch.status(),
                connected_at: None,
            });
        }
        infos
    }
}
