use super::*;
use mod_api::prelude::*;
use mod_api::{
    AudioRefusal, AudioStreamRef, AudioStreamSource, AudioStreamState, SoundSource,
    StreamPlacement, StreamSpec,
};
use std::sync::Mutex;

#[derive(Default)]
struct FakeStream {
    calls: Mutex<Vec<String>>,
    stopped: Mutex<bool>,
}

impl AudioStreamSource for FakeStream {
    fn push(&self, samples: &[i16]) -> u32 {
        if *self.stopped.lock().unwrap() {
            return 0;
        }
        self.calls
            .lock()
            .unwrap()
            .push(format!("push {}", samples.len()));
        samples.len() as u32
    }
    fn set_placement(&self, placement: StreamPlacement) -> bool {
        if *self.stopped.lock().unwrap() {
            return false;
        }
        self.calls
            .lock()
            .unwrap()
            .push(format!("placement {placement:?}"));
        true
    }
    fn set_volume(&self, volume: f32) -> bool {
        if *self.stopped.lock().unwrap() {
            return false;
        }
        self.calls
            .lock()
            .unwrap()
            .push(format!("volume {volume:.2}"));
        true
    }
    fn state(&self) -> AudioStreamState {
        if *self.stopped.lock().unwrap() {
            AudioStreamState::Stopped
        } else {
            AudioStreamState::Playing
        }
    }
    fn buffered_ms(&self) -> u32 {
        if *self.stopped.lock().unwrap() { 0 } else { 42 }
    }
    fn stop(&self) {
        *self.stopped.lock().unwrap() = true;
        self.calls.lock().unwrap().push("stop".into());
    }
}

struct Client {
    stream: Arc<FakeStream>,
}

impl mod_api::Host for Client {}
mod_api::impl_host_areas!(Client);
impl mod_api::ClientHost for Client {}
mod_api::impl_client_host_areas!(Client, except(audio));
impl AudioClientHost for Client {
    fn open_audio_stream(&self, _spec: &StreamSpec) -> Result<AudioStreamRef, AudioRefusal> {
        Ok(AudioStreamRef::from_source(self.stream.clone()))
    }
}

#[test]
fn audio_stream_round_trips_and_refuses_wrong_phase_by_name() {
    mod_api::__private::initialize().unwrap();
    let stream_impl = Arc::new(FakeStream::default());
    let mut client = Client {
        stream: stream_impl.clone(),
    };
    let mut frame = boundary::Frame::default();
    frame.set_client_host_mut(&mut client);
    let mut cx = Box::new(boundary::Cx::default());
    cx.frames.push(frame);
    let pointer = &mut *cx as *mut boundary::Cx;
    // SAFETY: client and cx remain live for this synchronous transport.
    let transport = unsafe { host_dispatch::transport(pointer) };
    let _transport = TransportScope(None);
    guest::set_transport(Some(transport));
    let _guest = guest::resource_scope();

    let spec = StreamSpec::new(48_000, 1, SoundSource::Voice);

    // Wrong phase returns AudioRefusal::Unavailable across Wire instead of trapping.
    {
        let _phase =
            mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::Registration);
        assert_eq!(
            guest::Guest.open_audio_stream(&spec).unwrap_err(),
            AudioRefusal::Unavailable
        );
    }

    // World phase opens a held stream handle; put_owned must not stop it on transfer.
    {
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let handle = guest::Guest.open_audio_stream(&spec).unwrap();
        assert_eq!(handle.state(), AudioStreamState::Playing);
        assert_eq!(handle.buffered_ms(), 42);
        assert_eq!(handle.push(&[100, -100, 200, -200]), 4);
        assert!(handle.set_volume(0.75));
        assert!(handle.set_placement(StreamPlacement::At {
            position: [1.0, 2.0, 3.0],
            range: 24.0,
        }));
        drop(handle);
    }

    let calls = stream_impl.calls.lock().unwrap().clone();
    assert_eq!(
        calls,
        vec![
            "push 4",
            "volume 0.75",
            "placement At { position: [1.0, 2.0, 3.0], range: 24.0 }",
            "stop",
        ]
    );
}
