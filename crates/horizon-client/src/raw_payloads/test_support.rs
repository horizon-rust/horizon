//! Scoped real registration/classification for resource-free actor routing tests.
//! This supplies application handlers, never a fake payload context or World.
use super::{Classified, Delivery, Endpoint, Incoming, Side, Transport};
use mod_api::{
    Hooks, IPayloadContext, IPayloadHandler, ModEntry, PayloadBytes, PayloadId, Registrar,
};
use std::sync::Arc;
pub(crate) const CHANNEL: &str = "raw_hub_probe:message";
struct Probe;
impl IPayloadHandler for Probe {
    fn handle(
        &self,
        _: PayloadBytes,
        _: &mut dyn IPayloadContext,
    ) -> Result<(), mod_api::PayloadHandleError> {
        Ok(())
    }
}
#[mod_api::__subscriptions]
impl Hooks for Probe {
    fn register(&self, registrar: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        registrar
            .payload_handlers()
            .registrar("1")
            .play_to_server(PayloadId(CHANNEL.into()), Arc::new(Probe));
    }
}
/// Keep the real owning mod enabled for the entire actor test, not just setup.
pub(crate) fn with_peer<R>(run: impl FnOnce(Arc<Transport>) -> R) -> R {
    mod_platform::testing::with_mods(
        vec![ModEntry::new("raw_hub_probe", Box::new(Probe))].into(),
        || {
            // with_mods installs callback ownership, not the load-owned Parts table.
            // Use the real registrar/installer before freezing this connection.
            mod_platform::__private::part_tests::install_parts_fixture(mod_api::__private::mods())
                .unwrap();
            let transport = Transport::capture(Side::Server).unwrap();
            assert!(
                transport.local.owns(CHANNEL),
                "fixture declaration was not installed"
            );
            transport
                .accept(transport.local.manifest.entries())
                .unwrap();
            transport.finish_configuration().unwrap();
            run(transport)
        },
    )
}
pub(crate) fn delivery(
    conn: u32,
    sender: crate::lan::PlayerSender,
    bytes: Vec<u8>,
) -> Box<Delivery> {
    let classified = Incoming::classify(
        sender.payload_transport(),
        horizon_protocol::payload_negotiation::Phase::Play,
        horizon_protocol::packets::configuration::CustomPayload {
            channel: CHANNEL.into(),
            data: bytes,
        },
    )
    .unwrap();
    let Classified::Application(incoming) = classified else {
        panic!("fixture registration must classify as application");
    };
    Box::new(Delivery {
        conn: Some(conn),
        endpoint: Endpoint::server(sender),
        incoming,
    })
}

pub(crate) const CLIENT_MAIN_CHANNEL: &str = "bundle_probe:main";
pub(crate) const CLIENT_NETWORK_CHANNEL: &str = "bundle_probe:network";

/// Records which bundled payloads its receiving executor ran, in order.
#[derive(Default)]
pub(crate) struct ClientProbe {
    calls: std::sync::Mutex<Vec<u8>>,
}
impl ClientProbe {
    pub(crate) fn calls(&self) -> Vec<u8> {
        self.calls.lock().unwrap().clone()
    }
}
impl IPayloadHandler for ClientProbe {
    fn handle(
        &self,
        bytes: PayloadBytes,
        _: &mut dyn IPayloadContext,
    ) -> Result<(), mod_api::PayloadHandleError> {
        self.calls
            .lock()
            .unwrap()
            .push(bytes.0.first().copied().unwrap_or_default());
        Ok(())
    }
}
struct ClientRegistration {
    main: Arc<ClientProbe>,
    network: Arc<ClientProbe>,
}
#[mod_api::__subscriptions]
impl Hooks for ClientRegistration {
    fn register(&self, registrar: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        let mut handlers = registrar.payload_handlers();
        let view = handlers.registrar("1");
        view.executes_on(mod_api::HandlerThread::Main)
            .play_to_client(
                PayloadId(CLIENT_MAIN_CHANNEL.into()),
                Some(self.main.clone()),
            );
        view.executes_on(mod_api::HandlerThread::Network)
            .play_to_client(
                PayloadId(CLIENT_NETWORK_CHANNEL.into()),
                Some(self.network.clone()),
            );
    }
}
/// A client installation with one MAIN and one NETWORK receiving handler,
/// negotiated and frozen exactly as `Session::start` does for a real session.
pub(crate) fn with_client_peer<R>(
    run: impl FnOnce(Arc<Transport>, Arc<ClientProbe>, Arc<ClientProbe>) -> R,
) -> R {
    let main = Arc::new(ClientProbe::default());
    let network = Arc::new(ClientProbe::default());
    let registration = ClientRegistration {
        main: main.clone(),
        network: network.clone(),
    };
    mod_platform::testing::with_mods(
        vec![ModEntry::new("bundle_probe", Box::new(registration))].into(),
        || {
            mod_platform::__private::part_tests::install_parts_fixture(mod_api::__private::mods())
                .unwrap();
            let transport = Transport::capture(Side::Client).unwrap();
            assert!(
                transport.local.owns(CLIENT_MAIN_CHANNEL),
                "fixture main declaration was not installed"
            );
            assert!(
                transport.local.owns(CLIENT_NETWORK_CHANNEL),
                "fixture network declaration was not installed"
            );
            transport
                .accept(transport.local.manifest.entries())
                .unwrap();
            transport.finish_configuration().unwrap();
            run(transport, main, network)
        },
    )
}

pub(crate) const RAW_SECRET: &str = "voicechat:secret";
pub(crate) const RAW_REQUEST: &str = "voicechat:request_secret";
pub(crate) const RAW_PROXY: &str = "bungeecord:main";

/// A client mod declaring raw channels, each with or without a client handler.
pub(crate) struct RawClientMod(pub(crate) Vec<(String, bool)>);
#[mod_api::__subscriptions]
impl Hooks for RawClientMod {
    fn register(&self, registrar: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        {
            let mut payloads = registrar.payload_handlers();
            let mut raw = payloads.registrar("1");
            for (id, _) in &self.0 {
                raw.play_raw(PayloadId(id.clone()), None);
            }
        }
        for (id, receives) in &self.0 {
            if *receives {
                registrar
                    .client_payload_handlers()
                    .register(&PayloadId(id.clone()), Arc::new(Probe));
            }
        }
    }
}
fn raw_client_mod(channels: &[(&str, bool)]) -> Box<RawClientMod> {
    Box::new(RawClientMod(
        channels
            .iter()
            .map(|(id, receives)| ((*id).to_owned(), *receives))
            .collect(),
    ))
}

/// A client with three raw-channel mods, in this load order: `voicechat` receives
/// `voicechat:secret` and only sends `voicechat:request_secret`; `voicebridge` receives
/// `voicechat:secret` and `bungeecord:main`; `voicequiet` declares `voicechat:secret` without
/// a client handler. Joined to a vanilla-shaped server: configuration ended with no
/// `horizon:payloads` offer, as `configure` admits a Paper server.
pub(crate) fn with_raw_client<R>(run: impl FnOnce(Arc<Transport>) -> R) -> R {
    let mods = vec![
        ModEntry::new(
            "voicechat",
            raw_client_mod(&[(RAW_SECRET, true), (RAW_REQUEST, false)]),
        ),
        ModEntry::new(
            "voicebridge",
            raw_client_mod(&[(RAW_SECRET, true), (RAW_PROXY, true)]),
        ),
        ModEntry::new("voicequiet", raw_client_mod(&[(RAW_SECRET, false)])),
    ];
    mod_platform::testing::with_mods(mods.into(), || {
        mod_platform::__private::part_tests::install_parts_fixture(mod_api::__private::mods())
            .unwrap();
        let transport = Transport::capture(Side::Client).unwrap();
        transport.accept_negotiated(&[], false).unwrap();
        transport.finish_configuration().unwrap();
        run(transport)
    })
}
