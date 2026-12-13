use super::*;

fn sine(hz: f32) -> Vec<f32> {
    (0..48_000)
        .map(|i| (std::f32::consts::TAU * hz * i as f32 / 48_000.0).sin() * 0.5)
        .collect()
}

fn fx_channel(samples: Vec<f32>, at: [f32; 3], looping: bool) -> Channel {
    Channel {
        samples: Some((Arc::new(samples), 48_000, 1)),
        position: 0.0,
        state: State::Playing,
        gain: 1.0,
        pitch: 1.0,
        linear: None,
        looping,
        at,
        relative: false,
        owner: 0,
        world: 0,
        started: None,
        unmuffled: false,
        played: None,
        rising: false,
        effects: mod_api::SoundEffects::NONE,
        fx: fx::VoiceFx::default(),
    }
}

#[test]
fn sound_effects_applied_from_first_frame_and_glides_live() {
    let mut mixer = Mixer::default();
    let mut c = fx_channel(sine(1000.0), [0.0, 0.0, 2.0], true);
    c.effects = mod_api::SoundEffects {
        gain: 0.0,
        ..mod_api::SoundEffects::NONE
    };
    mixer.channels.insert(1, c);

    let mut out = vec![0.0f32; 512 * 2];
    mix(&mut mixer, &mut out, 2, 48_000);
    assert!(
        out.iter().all(|&s| s == 0.0),
        "a sound started with effects.gain = 0 must be silent from frame 0"
    );

    mixer.channels.get_mut(&1).unwrap().effects.gain = 1.0;
    mix(&mut mixer, &mut out, 2, 48_000);
    let first_quarter_peak = out[..256].iter().fold(0.0f32, |m, s| m.max(s.abs()));
    let last_quarter_peak = out[768..].iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!(
        last_quarter_peak > first_quarter_peak * 2.0,
        "live gain change should glide smoothly across the buffer (start={first_quarter_peak}, end={last_quarter_peak})"
    );
}

#[test]
fn shared_reverb_sends_ring_out_and_are_muffled_when_muffle_is_on() {
    let mut mixer = Mixer::default();
    let mut impulse = vec![0.0f32; 48_000];
    for (i, s) in impulse.iter_mut().enumerate().take(256) {
        *s = (std::f32::consts::TAU * 6000.0 * (i as f32) / 48_000.0).sin() * 0.5;
    }
    let mut c = fx_channel(impulse, [0.0, 0.0, 2.0], false);
    c.effects = mod_api::SoundEffects {
        direct: 0.0,
        hall: 0.8,
        ..mod_api::SoundEffects::NONE
    };
    mixer.channels.insert(1, c);

    let mut buf = vec![0.0f32; 1024 * 2];
    mix(&mut mixer, &mut buf, 2, 48_000);
    mixer.channels.clear();
    assert!(mixer.reverbs.any_active());

    let mut unmuffled_energy = 0.0f32;
    for _ in 0..8 {
        mix(&mut mixer, &mut buf, 2, 48_000);
        unmuffled_energy += buf.iter().map(|s| s * s).sum::<f32>();
    }
    assert!(
        unmuffled_energy > 1e-4,
        "hall reverb tail should ring out after channel stops (energy={unmuffled_energy})"
    );

    let mut muffled_mixer = Mixer::default();
    let mut impulse2 = vec![0.0f32; 48_000];
    for (i, s) in impulse2.iter_mut().enumerate().take(256) {
        *s = (std::f32::consts::TAU * 6000.0 * (i as f32) / 48_000.0).sin() * 0.5;
    }
    let mut c2 = fx_channel(impulse2, [0.0, 0.0, 2.0], false);
    c2.effects = mod_api::SoundEffects {
        direct: 0.0,
        hall: 0.8,
        ..mod_api::SoundEffects::NONE
    };
    muffled_mixer.channels.insert(1, c2);
    muffled_mixer.muffle.target = [0.7, 1.0];
    muffled_mixer.muffle.current = [0.7, 1.0];
    mix(&mut muffled_mixer, &mut buf, 2, 48_000);
    muffled_mixer.channels.clear();
    let mut muffled_energy = 0.0f32;
    for _ in 0..8 {
        mix(&mut muffled_mixer, &mut buf, 2, 48_000);
        muffled_energy += buf.iter().map(|s| s * s).sum::<f32>();
    }
    assert!(
        muffled_energy < unmuffled_energy * 0.1,
        "reverb tail should be muffled with global muffle (unmuffled={unmuffled_energy}, muffled={muffled_energy})"
    );
}

#[test]
fn a_mono_output_plays_a_sound_with_effects_unpanned() {
    let mut mixer = Mixer::default();
    let mut c = fx_channel(sine(440.0), [-4.0, 0.0, 0.0], true);
    c.effects = mod_api::SoundEffects {
        lowpass: 2000.0,
        room: 0.5,
        ..mod_api::SoundEffects::NONE
    };
    mixer.channels.insert(1, c);

    let mut out = vec![0.0f32; 1024];
    mix(&mut mixer, &mut out, 1, 48_000);
    let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!(
        peak > 0.1,
        "mono output with effects should be audible (peak={peak})"
    );
    assert!(mixer.reverbs.any_active());
}

#[test]
fn huge_buffer_never_grows_reverb_send_buffer() {
    let mut mixer = Mixer::default();
    let mut c = fx_channel(sine(440.0), [0.0, 0.0, 2.0], true);
    c.effects = mod_api::SoundEffects {
        cavern: 0.4,
        ..mod_api::SoundEffects::NONE
    };
    mixer.channels.insert(1, c);

    let mut huge = vec![0.0f32; 8192 * 2];
    mix(&mut mixer, &mut huge, 2, 48_000);
    for send in &mixer.reverbs.sends {
        assert_eq!(send.len(), reverb::SEND_BLOCK_FRAMES);
    }
    assert!(huge.iter().any(|&s| s.abs() > 0.01));
}
