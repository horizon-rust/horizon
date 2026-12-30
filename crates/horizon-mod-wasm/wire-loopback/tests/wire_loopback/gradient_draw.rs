//! `WorldDrawContext::gradient_lines` and `gradient_quads` from a wasm mod reach the draw with
//! each colour in its place, and the answer comes back (#32094).
use super::*;
use mod_api::{DrawError, WorldDepth, WorldDrawContext, WorldGradientLine, WorldGradientQuad};

#[derive(Default)]
struct Draw {
    lines: Vec<WorldGradientLine>,
    quads: Vec<WorldGradientQuad>,
}
impl WorldDrawContext for Draw {
    fn gradient_lines(&mut self, lines: &[WorldGradientLine]) -> Result<(), DrawError> {
        self.lines.extend_from_slice(lines);
        Ok(())
    }
    fn gradient_quads(&mut self, quads: &[WorldGradientQuad]) -> Result<(), DrawError> {
        self.quads.extend_from_slice(quads);
        Err(DrawError::CapacityExceeded)
    }
}

#[test]
fn a_wasm_mods_gradient_line_and_quad_cross_in_the_worlds_draw() {
    let line = WorldGradientLine::new(
        [1.5, -64.0, 3.0e7],
        [2.5, -63.0, 3.0e7],
        0x80FF_0000,
        0xFF00_00FF,
        3.0,
        WorldDepth::ThroughWalls,
    );
    let quad = WorldGradientQuad::new(
        [
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
        ],
        [0xFF11_2233, 0x8044_5566, 0x4077_8899, 0x00AA_BBCC],
        WorldDepth::Tested,
    );
    let mut draw = Draw::default();
    {
        let mut frame = boundary::Frame::default();
        frame.set_world_draw_context_mut(&mut draw);
        mod_api::__private::initialize().unwrap();
        let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
        let mut cx = Box::new(boundary::Cx::default());
        cx.frames.push(frame);
        let pointer = &mut *cx as *mut boundary::Cx;
        guest::set_transport(Some(Rc::new(move |id, bytes| {
            let mut out = Writer::new();
            // SAFETY: cx and its frame's draw remain live for this synchronous transport.
            unsafe { boundary::serve(id, pointer, bytes, &mut out) }.unwrap();
            out.into_bytes()
        })));
        assert_eq!(
            WorldDrawContext::gradient_lines(&mut guest::Guest, &[line]),
            Ok(())
        );
        assert_eq!(
            WorldDrawContext::gradient_quads(&mut guest::Guest, &[quad]),
            Err(DrawError::CapacityExceeded)
        );
        guest::set_transport(None);
    }
    assert_eq!(draw.lines, [line]);
    assert_eq!(draw.quads, [quad]);
}
