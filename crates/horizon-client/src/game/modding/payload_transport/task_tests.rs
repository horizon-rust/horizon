//! The real integrated client answers a task, then two TCP peers have the
//! same task pending independently on their own configuration connections.
use super::config_tests::{configuration_peer, with_config_server};
use horizon_protocol::{
    connection::Connection,
    packets::{Empty, configuration as cfg, play},
};
use mod_api::{
    HandlerThread, Hooks, IPayloadContext, IPayloadHandler, ModEntry, PayloadBytes,
    PayloadContextError, PayloadDirection, PayloadHandleError, PayloadId, PayloadProtocol,
    PayloadWork, Registrar, Text,
};
use std::sync::Arc;

const NAME: &str = "game::payload_transport::task_tests::configuration_tasks_gate_each_join";
const CHANNEL: &str = "rules:sync";
const NOTICE: &str = "notice:note";

fn rules() -> PayloadId {
    PayloadId("rules:check".into())
}
fn ready() -> PayloadId {
    PayloadId("rules:done".into())
}
fn send(context: &mut dyn IPayloadContext, byte: u8) -> Result<(), String> {
    context
        .reply(&PayloadId(CHANNEL.into()), PayloadBytes(vec![byte]))
        .map(drop)
        .map_err(|e| format!("{e:?}"))
}

struct Rules;
#[mod_api::__subscriptions]
impl Hooks for Rules {
    fn register(&self, registrar: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        let mut event = registrar.payload_handlers();
        let mut view = event.registrar("1");
        view.configuration_task(rules(), |cx| {
            assert!(cx.server_host().is_ok());
            assert_eq!(cx.protocol(), PayloadProtocol::Configuration);
            assert!(matches!(cx.player(), Err(PayloadContextError::NoPlayer)));
            assert!(!cx.finish_configuration_task(&ready()));
            send(cx, 1)
        });
        view.executes_on(HandlerThread::Network)
            .configuration_bidirectional(
                PayloadId(CHANNEL.into()),
                Arc::new(Rules),
                Some(Arc::new(Rules)),
            )
            .configuration_task(ready(), |cx| {
                assert!(matches!(
                    cx.server_host(),
                    Err(PayloadContextError::WrongThread)
                ));
                assert!(cx.finish_configuration_task(&ready()));
                send(cx, 4)
            });
    }
}
impl IPayloadHandler for Rules {
    fn handle(
        &self,
        bytes: PayloadBytes,
        cx: &mut dyn IPayloadContext,
    ) -> Result<(), PayloadHandleError> {
        if cx.flow() == PayloadDirection::ToClient {
            assert!(!cx.finish_configuration_task(&rules()));
            if bytes.0 == [1] {
                send(cx, 2).map_err(PayloadHandleError::Failed)?;
            }
        } else if bytes.0 == [2] {
            cx.enqueue_work(Arc::new(Rules)).unwrap();
        } else {
            cx.disconnect(Text::literal("Rules rejected"));
        }
        Ok(())
    }
}
impl PayloadWork for Rules {
    fn run(&self, cx: &mut dyn IPayloadContext) -> Result<(), String> {
        assert!(cx.server_host().is_ok());
        assert!(cx.finish_configuration_task(&rules()));
        assert!(!cx.finish_configuration_task(&rules()));
        send(cx, 3)
    }
}

struct Notice;
#[mod_api::__subscriptions]
impl Hooks for Notice {
    fn register(&self, registrar: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        registrar
            .payload_handlers()
            .registrar("1")
            .configuration_to_server(PayloadId(NOTICE.into()), Arc::new(Notice));
    }
}
impl IPayloadHandler for Notice {
    fn handle(
        &self,
        _: PayloadBytes,
        cx: &mut dyn IPayloadContext,
    ) -> Result<(), PayloadHandleError> {
        assert!(!cx.finish_configuration_task(&rules()));
        send(cx, 5).map_err(PayloadHandleError::Failed)
    }
}

fn next(c: &mut Connection) -> cfg::Clientbound {
    let (id, bytes) = c.recv().unwrap();
    cfg::Clientbound::decode(id, &bytes).unwrap()
}
fn expect(c: &mut Connection, byte: u8) {
    match next(c) {
        cfg::Clientbound::CustomPayload(p) if p.channel == CHANNEL => assert_eq!(p.data, [byte]),
        packet => panic!("expected {byte} on {CHANNEL}, got {packet:?}"),
    }
}
fn send_to_server(c: &mut Connection, channel: &str, byte: u8) {
    c.send(
        &cfg::Serverbound::CustomPayload(cfg::CustomPayload {
            channel: channel.into(),
            data: vec![byte],
        })
        .encode(),
    )
    .unwrap();
}
fn join(port: u16, name: &str) -> Connection {
    let (mut c, _, known) = configuration_peer(port, name);
    c.send(&cfg::Serverbound::SelectKnownPacks(known).encode())
        .unwrap();
    loop {
        match next(&mut c) {
            cfg::Clientbound::UpdateTags(_) => break,
            cfg::Clientbound::FinishConfiguration(_) => panic!("joined before task"),
            cfg::Clientbound::Disconnect(d) => panic!("refused: {d:?}"),
            _ => {}
        }
    }
    expect(&mut c, 1);
    c
}

#[test]
#[ignore = "daily"]
fn configuration_tasks_gate_each_join() {
    super::tests::require_resources();
    if super::super::native_entity_refs::tests::run_fresh_cases(
        NAME,
        "HORIZON_CONFIG_TASK_CHILD",
        &["joins"],
    ) {
        return;
    }
    let mods = vec![
        ModEntry::new("rules", Box::new(Rules)),
        ModEntry::new("notice", Box::new(Notice)),
    ]
    .into();
    with_config_server(mods, |port, _| {
        let mut a = join(port, "PeerA");
        let mut b = join(port, "PeerB");
        send_to_server(&mut a, NOTICE, 0);
        expect(&mut a, 5);
        send_to_server(&mut b, CHANNEL, 2);
        expect(&mut b, 3);
        expect(&mut b, 4);
        assert!(matches!(
            next(&mut b),
            cfg::Clientbound::FinishConfiguration(_)
        ));
        b.send(&cfg::Serverbound::FinishConfiguration(Empty).encode())
            .unwrap();
        loop {
            let (id, body) = b.recv().unwrap();
            match play::Clientbound::decode(id, &body).unwrap() {
                play::Clientbound::Login(_) => break,
                play::Clientbound::Disconnect(p) => panic!("refused: {p:?}"),
                _ => {}
            }
        }
        send_to_server(&mut a, CHANNEL, 0);
        let cfg::Clientbound::Disconnect(d) = next(&mut a) else {
            panic!("the other connection's reply advanced a pending task")
        };
        assert_eq!(
            horizon_protocol::text::plain(&d.reason, &Default::default()),
            "Rules rejected"
        );
    });
}
