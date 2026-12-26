//! The sky bound of a terrain density: a cheap function that is never below it, so that the rows
//! where the bound is negative at every lattice corner need none of the density's 3D noise.
use super::*;

/// Above any density a vanilla-shaped graph gives: where the bound can prove nothing.
const UNKNOWN: f32 = 1e6;

/// A function on the lattice of interpolation corners, at or above the density at each of them.
/// The density of a block between eight corners is then at or below the largest of the eight,
/// wherever that is negative.
#[derive(Clone, Copy, Debug)]
pub struct SkyBound {
    pub function: FunctionId,
    /// The lattice's cell, `[x, y, z]`.
    pub cell: [i32; 3],
}

#[derive(Clone, Copy)]
struct Upper {
    id: FunctionId,
    /// Set once an upscale was passed: the function holds at that lattice's corners.
    cell: Option<[i32; 3]>,
    constant: bool,
}

impl DensityGraph {
    /// The sky bound of `density`, for a chunk with no world fields bound (no beardifier, no
    /// blending). None when the graph's shape gives no bound.
    pub fn sky_bound(&mut self, density: FunctionId) -> Option<SkyBound> {
        let upper = self.upper(density)?;
        Some(SkyBound {
            function: upper.id,
            cell: upper.cell?,
        })
    }

    /// Whether every value comes from constants, the height and functions of the column alone:
    /// no noise is read once per Y.
    fn reads_columns(&self, id: FunctionId) -> bool {
        let Ok(axes) = self.domain_axes(id) else {
            return false;
        };
        if axes & 2 == 0 {
            return true;
        }
        let Ok(entry) = self.entry(id) else {
            return false;
        };
        let Definition::Node(node) = &entry.definition else {
            return false;
        };
        match node {
            GraphNode::Constant(_) | GraphNode::Gradient { .. } => true,
            GraphNode::Reference { .. }
            | GraphNode::Cache(_)
            | GraphNode::Unary { .. }
            | GraphNode::Binary { .. }
            | GraphNode::Clamp { .. }
            | GraphNode::Lerp { .. } => {
                (node.clone().children_mut().into_iter()).all(|child| self.reads_columns(*child))
            }
            _ => false,
        }
    }

    /// [`Self::range`] of a chunk with no world fields bound.
    fn unbound_range(&self, id: FunctionId) -> Result<Interval, CompileError> {
        match &self.entry(id)?.definition {
            Definition::Node(GraphNode::WorldField(field)) => {
                Ok(Interval::exact(field.fallback())?)
            }
            Definition::Node(node) => self.node_range(node, |id| self.unbound_range(id)),
            _ => self.range(id),
        }
    }

    fn constant_upper(&mut self, value: f32) -> Option<Upper> {
        let id = self.insert(GraphNode::Constant(value)).ok()?;
        (!value.is_nan()).then_some(Upper {
            id,
            cell: None,
            constant: true,
        })
    }

    /// `node` over bounds that hold at the same points.
    fn upper_of(&mut self, node: GraphNode, inputs: &[Upper]) -> Option<Upper> {
        let mut cell = None;
        for input in inputs.iter().filter(|input| !input.constant) {
            match cell {
                None => cell = Some(input.cell),
                Some(cell) if cell == input.cell => {}
                Some(_) => return None,
            }
        }
        Some(Upper {
            id: self.insert(node).ok()?,
            cell: cell.flatten(),
            constant: cell.is_none(),
        })
    }

    fn upper(&mut self, id: FunctionId) -> Option<Upper> {
        if self.reads_columns(id) {
            let constant = matches!(
                self.entry(id).ok()?.definition,
                Definition::Node(GraphNode::Constant(_))
            );
            return Some(Upper {
                id,
                cell: None,
                constant,
            });
        }
        let Definition::Node(node) = self.entry(id).ok()?.definition.clone() else {
            return None;
        };
        match node {
            GraphNode::Reference { input, .. }
            | GraphNode::Cache(input)
            // Without a blender the density passes through.
            | GraphNode::BlendDensity(input) => self.upper(input),
            // The caller has no beardifier.
            GraphNode::WorldField(WorldField::Beardifier) => self.constant_upper(0.0),
            GraphNode::Noise { .. } | GraphNode::BlendedNoise(_) | GraphNode::IntervalSelect { .. } => {
                let max = self.unbound_range(id).ok()?.max();
                self.constant_upper(max)
            }
            GraphNode::Unary { kind, input } => match kind {
                GraphUnary::Cube
                | GraphUnary::HalfNegative
                | GraphUnary::QuarterNegative
                | GraphUnary::Squeeze => {
                    let input = self.upper(input)?;
                    self.upper_of(GraphNode::Unary { kind, input: input.id }, &[input])
                }
                _ => {
                    let max = self.unbound_range(id).ok()?.max();
                    self.constant_upper(max)
                }
            },
            GraphNode::Clamp { input, min, max } => {
                let input = self.upper(input)?;
                self.upper_of(GraphNode::Clamp { input: input.id, min, max }, &[input])
            }
            GraphNode::Binary { kind, left, right } => self.upper_binary(kind, left, right),
            GraphNode::Lerp { alpha, first, second } => {
                let range = self.unbound_range(alpha).ok()?;
                if !self.reads_columns(alpha) || range.min() < 0.0 || range.max() > 1.0 {
                    return None;
                }
                let (first, second) = (self.upper(first)?, self.upper(second)?);
                let alpha = Upper { id: alpha, cell: None, constant: false };
                self.upper_of(
                    GraphNode::Lerp { alpha: alpha.id, first: first.id, second: second.id },
                    &[alpha, first, second],
                )
            }
            // In range for every input at or below a bound under `max`: `inside` is what it gives.
            GraphNode::Choice { input, min, max, inside, .. } => {
                if self.unbound_range(input).ok()?.min() < min {
                    return None;
                }
                let input = self.upper(input)?;
                let inside = self.upper(inside)?;
                let unknown = self.constant_upper(UNKNOWN)?;
                self.upper_of(
                    GraphNode::Choice {
                        input: input.id,
                        min: f32::MIN,
                        max: max - max.abs() * 1e-3 - 1e-3,
                        inside: inside.id,
                        outside: unknown.id,
                    },
                    &[input, inside],
                )
            }
            GraphNode::Upscale { input, axes } => {
                if axes.iter().any(|axis| axis.mode != UpscaleMode::InterpolateLinear) {
                    return None;
                }
                self.at_corners(input, axes.map(|axis| axis.cell_size))
            }
            GraphNode::Interpolated { input, xz, y } => self.at_corners(input, [xz, y, xz]),
            _ => None,
        }
    }

    fn at_corners(&mut self, input: FunctionId, cell: [i32; 3]) -> Option<Upper> {
        let input = self.upper(input)?;
        input.cell.is_none().then_some(Upper {
            cell: Some(cell),
            ..input
        })
    }

    fn upper_binary(
        &mut self,
        kind: GraphBinary,
        left: FunctionId,
        right: FunctionId,
    ) -> Option<Upper> {
        match kind {
            GraphBinary::Add | GraphBinary::Maximum => {
                let (left, right) = (self.upper(left)?, self.upper(right)?);
                self.upper_of(
                    GraphNode::Binary {
                        kind,
                        left: left.id,
                        right: right.id,
                    },
                    &[left, right],
                )
            }
            // One side is enough. A constant one says nothing about the height.
            GraphBinary::Minimum => {
                let (left, right) = (self.upper(left), self.upper(right));
                let useful = |side: &Option<Upper>| side.filter(|upper| !upper.constant);
                useful(&left).or(useful(&right)).or(left).or(right)
            }
            GraphBinary::Multiply => {
                let positive = |id| matches!(self.resolve_references(id), Ok(Some(GraphNode::Constant(v))) if *v >= 0.0);
                let (input, factor) = if positive(right) {
                    (left, right)
                } else if positive(left) {
                    (right, left)
                } else {
                    let max = self.unbound_range(left).ok()?;
                    let max = max.multiply_range(self.unbound_range(right).ok()?).max();
                    return self.constant_upper(max);
                };
                let input = self.upper(input)?;
                self.upper_of(
                    GraphNode::Binary {
                        kind,
                        left: input.id,
                        right: factor,
                    },
                    &[input],
                )
            }
            GraphBinary::Subtract | GraphBinary::Divide => None,
        }
    }
}
