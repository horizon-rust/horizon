//! Older native menu mods call this hook directly to reset just the retry tracker.
//! The official client supplies the implementation. Other connection hooks never
//! see a synthetic leave or join when a menu resets the tracker.
pub use horizon_hooks::Reconnect as Retry;
use horizon_hooks::disconnect::provider;

pub struct AutoReconnect;
pub static HOOKS: AutoReconnect = AutoReconnect;

impl AutoReconnect {
    pub fn set_enabled(&self, on: bool) {
        if let Some(policy) = provider() {
            policy.set_enabled(on);
        }
    }
}

impl horizon_hooks::Hooks for AutoReconnect {
    fn connecting(&self, server: &horizon_hooks::Server<'_>) {
        if let Some(policy) = provider() {
            policy.connecting(server);
        }
    }
    fn joined(&self) {
        if let Some(policy) = provider() {
            policy.joined();
        }
    }
    fn left(&self) {
        if let Some(policy) = provider() {
            policy.left();
        }
    }
    fn ended(&self, end: &horizon_hooks::Ended<'_>) -> Option<Retry> {
        provider()?.ended(end)
    }
}

pub use horizon_hooks::disconnect::temporary as allowed;

#[cfg(test)]
mod tests {
    use super::allowed;

    #[test]
    fn keys_decide_whatever_language_resolved_the_text() {
        // A zh_cn client resolves the server's and the session service's
        // texts: the keyword scan of the text would see none of the
        // English words, the keys do. A tiny fake language file stands in
        // for vanilla's; Horizon's bundled strings come with the map.
        use horizon_client_core::lang::{Language, ResourceSource};
        use std::collections::HashMap;
        struct Mem(HashMap<String, Vec<u8>>);
        impl ResourceSource for Mem {
            fn read(&self, path: &str) -> Option<Vec<u8>> {
                self.0.get(path).cloned()
            }
        }
        let mem = Mem(HashMap::from([(
            "assets/minecraft/lang/zh_cn.json".into(),
            r#"{
                "multiplayer.disconnect.server_shutdown": "服务器已关闭",
                "multiplayer.disconnect.server_full": "服务器已满！",
                "multiplayer.disconnect.slow_login": "登录超时",
                "multiplayer.disconnect.kicked": "被管理员踢出游戏",
                "multiplayer.disconnect.banned": "你已被此服务器封禁",
                "multiplayer.disconnect.not_whitelisted": "你不在此服务器的白名单中！",
                "disconnect.loginFailedInfo.invalidSession": "无效会话（请尝试重启游戏及启动器）"
            }"#
            .as_bytes()
            .to_vec(),
        )]));
        let lang = Language::load(&[&mem], "zh_cn");
        let zh = |key: &str| lang.get(key).unwrap_or(key).to_owned();
        assert_eq!(zh("multiplayer.disconnect.server_shutdown"), "服务器已关闭");
        // Proofreaders change Horizon's own texts at any time, so the file says what to expect.
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../horizon-client/assets/horizon/lang/zh_cn.json");
        let file: HashMap<String, String> =
            serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        assert_eq!(
            zh("horizon.multiplayer.not_signed_in"),
            file["horizon.multiplayer.not_signed_in"]
        );
        // Shutdowns, a full server and a slow login are retried, kicks and
        // bans are not — whatever the resolved text says.
        assert!(allowed(
            &zh("multiplayer.disconnect.server_shutdown"),
            Some("multiplayer.disconnect.server_shutdown"),
            true
        ));
        assert!(allowed(
            &zh("multiplayer.disconnect.server_full"),
            Some("multiplayer.disconnect.server_full"),
            true
        ));
        assert!(allowed(
            &zh("multiplayer.disconnect.slow_login"),
            Some("multiplayer.disconnect.slow_login"),
            true
        ));
        assert!(!allowed(
            &zh("multiplayer.disconnect.kicked"),
            Some("multiplayer.disconnect.kicked"),
            true
        ));
        assert!(!allowed(
            &zh("multiplayer.disconnect.banned"),
            Some("multiplayer.disconnect.banned"),
            true
        ));
        assert!(!allowed(
            &zh("multiplayer.disconnect.not_whitelisted"),
            Some("multiplayer.disconnect.not_whitelisted"),
            true
        ));
        assert!(!allowed(
            &zh("disconnect.loginFailedInfo.invalidSession"),
            Some("disconnect.loginFailedInfo.invalidSession"),
            false
        ));
        assert!(!allowed(
            &zh("horizon.multiplayer.not_signed_in"),
            Some("horizon.multiplayer.not_signed_in"),
            true
        ));
        // Unknown and missing keys fall back to the text scan.
        assert!(allowed(
            "Connection reset by peer (os error 104)",
            Some("made.up.key"),
            false
        ));
        assert!(allowed("Connection refused (os error 111)", None, false));
        assert!(!allowed("Go away", Some("made.up.key"), true));
    }
}
