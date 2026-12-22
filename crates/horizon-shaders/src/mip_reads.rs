//! Static analysis of which sampled-texture bindings in a naga module can observe mip levels
//! beyond level 0 (or query `NumLevels`).
//!
//! Used by `PackPost` to avoid allocating and regenerating mipmap chains that a shader pack
//! declares (`colortex<n>MipmapEnabled = true`) when no reachable pass reads past mip level 0
//! before the buffer is overwritten or the frame ends.

use std::collections::{BTreeSet, HashSet};

use naga::{
    AddressSpace, Block, Expression, Function, GlobalVariable, Handle, ImageQuery, Literal, Module,
    RayQueryFunction, SampleLevel, ScalarKind, Statement, TypeInner, UnaryOperator,
};

/// Upper bound on `(function, image-argument-bindings)` specializations walked per module before
/// falling back conservatively to marking every sampled-texture global as mip-read.
const MAX_SPECIALIZATIONS: usize = 4096;

/// Module-wide work budget across statements, expressions, and specialization entries before
/// falling back conservatively to marking every sampled-texture global as mip-read.
const MAX_STEPS: usize = 500_000;

/// Upper bound on constant-expression evaluation recursion depth.
const MAX_CONST_DEPTH: u32 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum ImageOrigin {
    Global(Handle<GlobalVariable>),
    Unknown,
}

/// Returns the `(group, binding)` pairs of texture globals in `module` that any reachable
/// operation may read beyond mip level 0 or observe via `ImageQuery::NumLevels`.
///
/// Operations that only touch level 0 (`SampleLevel::Zero`, `SampleLevel::Exact(<= 0.0)`,
/// `gather: Some(_)`, `ImageLoad` with `level: None | Some(0)`, `ImageQuery::Size` with
/// `level: None | Some(0)`, `NumLayers`, `NumSamples`) do not mark the binding.
/// Any unresolved image expression or analysis-budget overflow conservatively marks
/// every sampled-texture global in `module`.
pub fn module_mip_read_bindings(module: &Module) -> BTreeSet<(u32, u32)> {
    module_mip_read_bindings_with_budget(module, MAX_SPECIALIZATIONS, MAX_STEPS)
}

fn module_mip_read_bindings_with_budget(
    module: &Module,
    max_specializations: usize,
    max_steps: usize,
) -> BTreeSet<(u32, u32)> {
    let mut analyzer = Analyzer {
        module,
        mip_reads: BTreeSet::new(),
        visited: HashSet::new(),
        steps: 0,
        max_specializations,
        max_steps,
        conservative_all: false,
    };

    for ep in &module.entry_points {
        analyzer.walk_function(&ep.function, None, &[]);
        if analyzer.conservative_all {
            break;
        }
    }

    if analyzer.conservative_all {
        all_texture_bindings(module)
    } else {
        analyzer.mip_reads
    }
}

fn all_texture_bindings(module: &Module) -> BTreeSet<(u32, u32)> {
    let mut out = BTreeSet::new();
    for (_, gv) in module.global_variables.iter() {
        if gv.space == AddressSpace::Handle
            && matches!(module.types[gv.ty].inner, TypeInner::Image { .. })
            && let Some(binding) = &gv.binding
        {
            out.insert((binding.group, binding.binding));
        }
    }
    out
}

struct Analyzer<'a> {
    module: &'a Module,
    mip_reads: BTreeSet<(u32, u32)>,
    visited: HashSet<(Handle<Function>, Vec<(u32, ImageOrigin)>)>,
    steps: usize,
    max_specializations: usize,
    max_steps: usize,
    conservative_all: bool,
}

impl<'a> Analyzer<'a> {
    fn charge(&mut self, cost: usize) -> bool {
        self.steps = self.steps.saturating_add(cost);
        if self.steps > self.max_steps {
            self.conservative_all = true;
            return false;
        }
        true
    }

    fn walk_function(
        &mut self,
        func: &'a Function,
        handle: Option<Handle<Function>>,
        arg_origins: &[(u32, ImageOrigin)],
    ) {
        if self.conservative_all {
            return;
        }
        if let Some(fh) = handle {
            if self.visited.len() >= self.max_specializations {
                self.conservative_all = true;
                return;
            }
            let key = (fh, arg_origins.to_vec());
            if !self.visited.insert(key) {
                return;
            }
        }
        // Charge for allocating `seen_exprs` and tracking `arg_origins` so repeated calls into a
        // huge function cannot cause superlinear memory zeroing or CPU time.
        if !self.charge(func.expressions.len().max(1) + arg_origins.len()) {
            return;
        }
        let mut seen_exprs = vec![false; func.expressions.len()];
        self.walk_block(func, &func.body, arg_origins, &mut seen_exprs);
    }

    fn walk_block(
        &mut self,
        func: &'a Function,
        block: &'a Block,
        arg_origins: &[(u32, ImageOrigin)],
        seen_exprs: &mut [bool],
    ) {
        for stmt in block {
            if self.conservative_all || !self.charge(1) {
                return;
            }
            match stmt {
                Statement::Emit(range) => {
                    for expr in range.clone() {
                        self.walk_expr(func, expr, arg_origins, seen_exprs);
                    }
                }
                Statement::Block(inner) => self.walk_block(func, inner, arg_origins, seen_exprs),
                Statement::If {
                    condition,
                    accept,
                    reject,
                } => {
                    self.walk_expr(func, *condition, arg_origins, seen_exprs);
                    self.walk_block(func, accept, arg_origins, seen_exprs);
                    self.walk_block(func, reject, arg_origins, seen_exprs);
                }
                Statement::Switch { selector, cases } => {
                    self.walk_expr(func, *selector, arg_origins, seen_exprs);
                    for case in cases {
                        self.walk_block(func, &case.body, arg_origins, seen_exprs);
                    }
                }
                Statement::Loop {
                    body,
                    continuing,
                    break_if,
                } => {
                    self.walk_block(func, body, arg_origins, seen_exprs);
                    self.walk_block(func, continuing, arg_origins, seen_exprs);
                    if let Some(cond) = break_if {
                        self.walk_expr(func, *cond, arg_origins, seen_exprs);
                    }
                }
                Statement::Store { pointer, value } => {
                    self.walk_expr(func, *pointer, arg_origins, seen_exprs);
                    self.walk_expr(func, *value, arg_origins, seen_exprs);
                }
                Statement::ImageStore {
                    image,
                    coordinate,
                    array_index,
                    value,
                } => {
                    self.walk_expr(func, *image, arg_origins, seen_exprs);
                    self.walk_expr(func, *coordinate, arg_origins, seen_exprs);
                    if let Some(ai) = array_index {
                        self.walk_expr(func, *ai, arg_origins, seen_exprs);
                    }
                    self.walk_expr(func, *value, arg_origins, seen_exprs);
                }
                Statement::ImageAtomic {
                    image,
                    coordinate,
                    array_index,
                    value,
                    ..
                } => {
                    self.walk_expr(func, *image, arg_origins, seen_exprs);
                    self.walk_expr(func, *coordinate, arg_origins, seen_exprs);
                    if let Some(ai) = array_index {
                        self.walk_expr(func, *ai, arg_origins, seen_exprs);
                    }
                    self.walk_expr(func, *value, arg_origins, seen_exprs);
                }
                Statement::Atomic {
                    pointer,
                    value,
                    result,
                    ..
                } => {
                    self.walk_expr(func, *pointer, arg_origins, seen_exprs);
                    self.walk_expr(func, *value, arg_origins, seen_exprs);
                    if let Some(r) = result {
                        self.walk_expr(func, *r, arg_origins, seen_exprs);
                    }
                }
                Statement::WorkGroupUniformLoad { pointer, result } => {
                    self.walk_expr(func, *pointer, arg_origins, seen_exprs);
                    self.walk_expr(func, *result, arg_origins, seen_exprs);
                }
                Statement::Call {
                    function,
                    arguments,
                    result,
                } => {
                    for &arg in arguments {
                        self.walk_expr(func, arg, arg_origins, seen_exprs);
                    }
                    if let Some(r) = result {
                        self.walk_expr(func, *r, arg_origins, seen_exprs);
                    }
                    let callee = &self.module.functions[*function];
                    let mapped: Vec<(u32, ImageOrigin)> = arguments
                        .iter()
                        .enumerate()
                        .filter_map(|(i, &arg)| {
                            let is_img = callee
                                .arguments
                                .get(i)
                                .is_some_and(|a| is_image_type(self.module, a.ty));
                            is_img.then(|| {
                                (
                                    i as u32,
                                    resolve_image_origin(self.module, func, arg, arg_origins),
                                )
                            })
                        })
                        .collect();
                    self.walk_function(callee, Some(*function), &mapped);
                }
                Statement::Return { value } => {
                    if let Some(v) = value {
                        self.walk_expr(func, *v, arg_origins, seen_exprs);
                    }
                }
                Statement::SubgroupBallot { predicate, result } => {
                    if let Some(p) = predicate {
                        self.walk_expr(func, *p, arg_origins, seen_exprs);
                    }
                    self.walk_expr(func, *result, arg_origins, seen_exprs);
                }
                Statement::SubgroupCollectiveOperation {
                    argument, result, ..
                }
                | Statement::SubgroupGather {
                    argument, result, ..
                }
                | Statement::SubgroupBallotFindBit {
                    argument, result, ..
                } => {
                    self.walk_expr(func, *argument, arg_origins, seen_exprs);
                    self.walk_expr(func, *result, arg_origins, seen_exprs);
                }
                Statement::DebugPrintf { arguments, .. } => {
                    for &arg in arguments {
                        self.walk_expr(func, arg, arg_origins, seen_exprs);
                    }
                }
                Statement::RayQuery { query, fun } => {
                    self.walk_expr(func, *query, arg_origins, seen_exprs);
                    match fun {
                        RayQueryFunction::Initialize {
                            acceleration_structure,
                            descriptor,
                        } => {
                            self.walk_expr(func, *acceleration_structure, arg_origins, seen_exprs);
                            self.walk_expr(func, *descriptor, arg_origins, seen_exprs);
                        }
                        RayQueryFunction::Proceed { result } => {
                            self.walk_expr(func, *result, arg_origins, seen_exprs);
                        }
                        RayQueryFunction::GenerateIntersection { hit_t } => {
                            self.walk_expr(func, *hit_t, arg_origins, seen_exprs);
                        }
                        RayQueryFunction::ConfirmIntersection
                        | RayQueryFunction::Terminate
                        | RayQueryFunction::Begin => {}
                    }
                }
                Statement::CooperativeStore { target, data } => {
                    self.walk_expr(func, *target, arg_origins, seen_exprs);
                    self.walk_expr(func, data.pointer, arg_origins, seen_exprs);
                    self.walk_expr(func, data.stride, arg_origins, seen_exprs);
                }
                Statement::Break
                | Statement::Continue
                | Statement::Kill
                | Statement::ControlBarrier(_)
                | Statement::MemoryBarrier(_)
                | Statement::RayPipelineFunction(_)
                | Statement::HitObject { .. } => {}
            }
        }
    }

    fn walk_expr(
        &mut self,
        func: &'a Function,
        expr: Handle<Expression>,
        arg_origins: &[(u32, ImageOrigin)],
        seen: &mut [bool],
    ) {
        if self.conservative_all {
            return;
        }
        let idx = expr.index();
        if idx >= seen.len() || seen[idx] {
            return;
        }
        seen[idx] = true;
        if !self.charge(1) {
            return;
        }

        match &func.expressions[expr] {
            Expression::ImageSample {
                image,
                gather,
                level,
                coordinate,
                array_index,
                offset,
                depth_ref,
                ..
            } => {
                self.walk_expr(func, *coordinate, arg_origins, seen);
                if let Some(ai) = array_index {
                    self.walk_expr(func, *ai, arg_origins, seen);
                }
                if let Some(off) = offset {
                    self.walk_expr(func, *off, arg_origins, seen);
                }
                if let Some(dr) = depth_ref {
                    self.walk_expr(func, *dr, arg_origins, seen);
                }
                let needs_mips = if gather.is_some() {
                    false
                } else {
                    match *level {
                        SampleLevel::Zero => false,
                        SampleLevel::Exact(lod) => {
                            self.walk_expr(func, lod, arg_origins, seen);
                            !is_const_non_positive_float(self.module, func, lod)
                        }
                        SampleLevel::Bias(b) => {
                            self.walk_expr(func, b, arg_origins, seen);
                            true
                        }
                        SampleLevel::Gradient { x, y } => {
                            self.walk_expr(func, x, arg_origins, seen);
                            self.walk_expr(func, y, arg_origins, seen);
                            true
                        }
                        SampleLevel::Auto => true,
                    }
                };
                if needs_mips {
                    self.mark_image(func, *image, arg_origins);
                }
            }
            Expression::ImageLoad {
                image,
                coordinate,
                array_index,
                sample,
                level,
            } => {
                self.walk_expr(func, *coordinate, arg_origins, seen);
                if let Some(ai) = array_index {
                    self.walk_expr(func, *ai, arg_origins, seen);
                }
                if let Some(s) = sample {
                    self.walk_expr(func, *s, arg_origins, seen);
                }
                let needs_mips = match *level {
                    None => false,
                    Some(lod) => {
                        self.walk_expr(func, lod, arg_origins, seen);
                        !is_const_zero_int(self.module, &func.expressions, lod, 0)
                    }
                };
                if needs_mips {
                    self.mark_image(func, *image, arg_origins);
                }
            }
            Expression::ImageQuery { image, query } => {
                let needs_mips = match *query {
                    ImageQuery::NumLevels => true,
                    ImageQuery::NumLayers | ImageQuery::NumSamples => false,
                    ImageQuery::Size { level: None } => false,
                    ImageQuery::Size { level: Some(lod) } => {
                        self.walk_expr(func, lod, arg_origins, seen);
                        !is_const_zero_int(self.module, &func.expressions, lod, 0)
                    }
                };
                if needs_mips {
                    self.mark_image(func, *image, arg_origins);
                }
            }
            Expression::Compose { components, .. } => {
                for &c in components {
                    self.walk_expr(func, c, arg_origins, seen);
                }
            }
            Expression::Access { base, index } => {
                self.walk_expr(func, *base, arg_origins, seen);
                self.walk_expr(func, *index, arg_origins, seen);
            }
            Expression::AccessIndex { base, .. }
            | Expression::Splat { value: base, .. }
            | Expression::Swizzle { vector: base, .. }
            | Expression::Load { pointer: base }
            | Expression::Unary { expr: base, .. }
            | Expression::As { expr: base, .. }
            | Expression::Bitcast { expr: base, .. }
            | Expression::Derivative { expr: base, .. }
            | Expression::Relational { argument: base, .. }
            | Expression::ArrayLength(base)
            | Expression::RayQueryVertexPositions { query: base, .. }
            | Expression::RayQueryGetIntersection { query: base, .. }
            | Expression::HitObjectQuery {
                hit_object: base, ..
            } => {
                self.walk_expr(func, *base, arg_origins, seen);
            }
            Expression::Binary { left, right, .. } => {
                self.walk_expr(func, *left, arg_origins, seen);
                self.walk_expr(func, *right, arg_origins, seen);
            }
            Expression::Select {
                condition,
                accept,
                reject,
            } => {
                self.walk_expr(func, *condition, arg_origins, seen);
                self.walk_expr(func, *accept, arg_origins, seen);
                self.walk_expr(func, *reject, arg_origins, seen);
            }
            Expression::Math {
                arg,
                arg1,
                arg2,
                arg3,
                ..
            } => {
                self.walk_expr(func, *arg, arg_origins, seen);
                if let Some(a) = arg1 {
                    self.walk_expr(func, *a, arg_origins, seen);
                }
                if let Some(a) = arg2 {
                    self.walk_expr(func, *a, arg_origins, seen);
                }
                if let Some(a) = arg3 {
                    self.walk_expr(func, *a, arg_origins, seen);
                }
            }
            Expression::CooperativeLoad { data, .. } => {
                self.walk_expr(func, data.pointer, arg_origins, seen);
                self.walk_expr(func, data.stride, arg_origins, seen);
            }
            Expression::CooperativeMultiplyAdd { a, b, c } => {
                self.walk_expr(func, *a, arg_origins, seen);
                self.walk_expr(func, *b, arg_origins, seen);
                self.walk_expr(func, *c, arg_origins, seen);
            }
            Expression::Literal(_)
            | Expression::Constant(_)
            | Expression::Override(_)
            | Expression::ZeroValue(_)
            | Expression::FunctionArgument(_)
            | Expression::GlobalVariable(_)
            | Expression::LocalVariable(_)
            | Expression::CallResult(_)
            | Expression::AtomicResult { .. }
            | Expression::WorkGroupUniformLoadResult { .. }
            | Expression::RayQueryProceedResult
            | Expression::SubgroupBallotResult
            | Expression::SubgroupOperationResult { .. } => {}
        }
    }

    fn mark_image(
        &mut self,
        func: &Function,
        image: Handle<Expression>,
        arg_origins: &[(u32, ImageOrigin)],
    ) {
        match resolve_image_origin(self.module, func, image, arg_origins) {
            ImageOrigin::Global(gv) => {
                if let Some(binding) = &self.module.global_variables[gv].binding {
                    self.mip_reads.insert((binding.group, binding.binding));
                }
            }
            ImageOrigin::Unknown => {
                self.conservative_all = true;
            }
        }
    }
}

fn is_image_type(module: &Module, ty: Handle<naga::Type>) -> bool {
    match module.types[ty].inner {
        TypeInner::Image { .. } => true,
        TypeInner::Pointer { base, .. } => {
            matches!(module.types[base].inner, TypeInner::Image { .. })
        }
        _ => false,
    }
}

fn resolve_image_origin(
    module: &Module,
    func: &Function,
    expr: Handle<Expression>,
    arg_origins: &[(u32, ImageOrigin)],
) -> ImageOrigin {
    let mut cur = expr;
    for _ in 0..8 {
        match func.expressions[cur] {
            Expression::GlobalVariable(gv) => {
                if matches!(
                    module.types[module.global_variables[gv].ty].inner,
                    TypeInner::Image { .. }
                ) {
                    return ImageOrigin::Global(gv);
                }
                return ImageOrigin::Unknown;
            }
            Expression::Load { pointer } => cur = pointer,
            Expression::FunctionArgument(idx) => {
                return arg_origins
                    .iter()
                    .find_map(|&(i, origin)| (i == idx).then_some(origin))
                    .unwrap_or(ImageOrigin::Unknown);
            }
            _ => return ImageOrigin::Unknown,
        }
    }
    ImageOrigin::Unknown
}

fn is_const_non_positive_float(module: &Module, func: &Function, expr: Handle<Expression>) -> bool {
    eval_float(module, &func.expressions, expr, 0).is_some_and(|v| v.is_finite() && v <= 0.0)
}

/// Returns `true` only when `expr` is provably the constant integer `0` (preserving exactness
/// across signed/unsigned conversions and negation of `0`).
fn is_const_zero_int(
    module: &Module,
    arena: &naga::Arena<Expression>,
    expr: Handle<Expression>,
    depth: u32,
) -> bool {
    if depth >= MAX_CONST_DEPTH {
        return false;
    }
    match arena[expr] {
        Expression::Literal(
            Literal::I32(0)
            | Literal::U32(0)
            | Literal::I64(0)
            | Literal::U64(0)
            | Literal::AbstractInt(0),
        )
        | Expression::ZeroValue(_) => true,
        Expression::Constant(c) => is_const_zero_int(
            module,
            &module.global_expressions,
            module.constants[c].init,
            depth + 1,
        ),
        Expression::Unary {
            op: UnaryOperator::Negate,
            expr,
        } => is_const_zero_int(module, arena, expr, depth + 1),
        Expression::As { expr, target }
            if matches!(target.kind, ScalarKind::Sint | ScalarKind::Uint) =>
        {
            is_const_zero_int(module, arena, expr, depth + 1)
        }
        _ => false,
    }
}

fn eval_float(
    module: &Module,
    arena: &naga::Arena<Expression>,
    expr: Handle<Expression>,
    depth: u32,
) -> Option<f64> {
    if depth >= MAX_CONST_DEPTH {
        return None;
    }
    match arena[expr] {
        Expression::Literal(Literal::F32(v)) => v.is_finite().then_some(f64::from(v)),
        Expression::Literal(Literal::F64(v)) => v.is_finite().then_some(v),
        Expression::Literal(Literal::F16(v)) => {
            let f = f32::from(v);
            f.is_finite().then_some(f64::from(f))
        }
        Expression::Literal(Literal::AbstractFloat(v)) => v.is_finite().then_some(v),
        Expression::ZeroValue(_) => Some(0.0),
        Expression::Constant(c) => eval_float(
            module,
            &module.global_expressions,
            module.constants[c].init,
            depth + 1,
        ),
        Expression::Unary {
            op: UnaryOperator::Negate,
            expr,
        } => eval_float(module, arena, expr, depth + 1).map(|v| -v),
        Expression::As { expr, target } if target.kind == ScalarKind::Float => {
            if let Some(v) = eval_float(module, arena, expr, depth + 1) {
                match target.width {
                    4 => {
                        let f = v as f32;
                        f.is_finite().then_some(f64::from(f))
                    }
                    8 => v.is_finite().then_some(v),
                    _ => (v == 0.0).then_some(0.0),
                }
            } else if is_const_zero_int(module, arena, expr, depth + 1) {
                Some(0.0)
            } else {
                None
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use naga::{EntryPoint, ImageClass, ImageDimension, ResourceBinding, ShaderStage, Span, Type};

    fn two_texture_module_with_unknown_sample() -> Module {
        let mut module = Module::default();
        let img_ty = module.types.insert(
            Type {
                name: None,
                inner: TypeInner::Image {
                    dim: ImageDimension::D2,
                    arrayed: false,
                    class: ImageClass::Sampled {
                        kind: ScalarKind::Float,
                        multi: false,
                    },
                },
            },
            Span::UNDEFINED,
        );
        let samp_ty = module.types.insert(
            Type {
                name: None,
                inner: TypeInner::Sampler { comparison: false },
            },
            Span::UNDEFINED,
        );
        let gv0 = module.global_variables.append(
            GlobalVariable {
                name: Some("t0".into()),
                space: AddressSpace::Handle,
                binding: Some(ResourceBinding {
                    group: 0,
                    binding: 2,
                }),
                ty: img_ty,
                init: None,
                memory_decorations: naga::MemoryDecorations::empty(),
            },
            Span::UNDEFINED,
        );
        let _gv1 = module.global_variables.append(
            GlobalVariable {
                name: Some("t1".into()),
                space: AddressSpace::Handle,
                binding: Some(ResourceBinding {
                    group: 0,
                    binding: 4,
                }),
                ty: img_ty,
                init: None,
                memory_decorations: naga::MemoryDecorations::empty(),
            },
            Span::UNDEFINED,
        );
        let samp = module.global_variables.append(
            GlobalVariable {
                name: Some("s0".into()),
                space: AddressSpace::Handle,
                binding: Some(ResourceBinding {
                    group: 0,
                    binding: 3,
                }),
                ty: samp_ty,
                init: None,
                memory_decorations: naga::MemoryDecorations::empty(),
            },
            Span::UNDEFINED,
        );
        let mut func = Function::default();
        let coord = func
            .expressions
            .append(Expression::Literal(Literal::F32(0.5)), Span::UNDEFINED);
        let img = func
            .expressions
            .append(Expression::GlobalVariable(gv0), Span::UNDEFINED);
        let s = func
            .expressions
            .append(Expression::GlobalVariable(samp), Span::UNDEFINED);
        let sample = func.expressions.append(
            Expression::ImageSample {
                image: img,
                sampler: s,
                gather: None,
                coordinate: coord,
                array_index: None,
                offset: None,
                level: SampleLevel::Zero,
                depth_ref: None,
                clamp_to_edge: false,
            },
            Span::UNDEFINED,
        );
        func.body.push(
            Statement::Emit(naga::Range::new_from_bounds(sample, sample)),
            Span::UNDEFINED,
        );
        module.entry_points.push(EntryPoint {
            name: "main".into(),
            stage: ShaderStage::Fragment,
            function: func,
            early_depth_test: None,
            workgroup_size: [0; 3],
            workgroup_size_overrides: None,
            mesh_info: None,
            task_payload: None,
            incoming_ray_payload: None,
        });
        module
    }

    #[test]
    fn budget_overflow_falls_back_to_all_texture_bindings() {
        let module = two_texture_module_with_unknown_sample();
        // Normal budget sees only SampleLevel::Zero -> empty set.
        assert!(module_mip_read_bindings(&module).is_empty());
        // Exhausted step budget falls back conservatively to both texture globals.
        assert_eq!(
            module_mip_read_bindings_with_budget(&module, MAX_SPECIALIZATIONS, 1),
            BTreeSet::from([(0, 2), (0, 4)])
        );
    }

    #[test]
    fn unknown_image_origin_falls_back_to_all_texture_bindings() {
        let mut module = two_texture_module_with_unknown_sample();
        let func = &mut module.entry_points[0].function;
        let idx = func
            .expressions
            .append(Expression::Literal(Literal::U32(0)), Span::UNDEFINED);
        let base = func
            .expressions
            .iter()
            .find_map(|(h, e)| matches!(e, Expression::GlobalVariable(_)).then_some(h))
            .unwrap();
        // Indexed image (e.g. binding_array) cannot resolve to one GlobalVariable.
        let indexed = func
            .expressions
            .append(Expression::Access { base, index: idx }, Span::UNDEFINED);
        let s = func
            .expressions
            .iter()
            .filter_map(|(h, e)| matches!(e, Expression::GlobalVariable(_)).then_some(h))
            .nth(1)
            .unwrap();
        let sample = func.expressions.append(
            Expression::ImageSample {
                image: indexed,
                sampler: s,
                gather: None,
                coordinate: idx,
                array_index: None,
                offset: None,
                level: SampleLevel::Auto,
                depth_ref: None,
                clamp_to_edge: false,
            },
            Span::UNDEFINED,
        );
        func.body.push(
            Statement::Emit(naga::Range::new_from_bounds(sample, sample)),
            Span::UNDEFINED,
        );
        assert_eq!(
            module_mip_read_bindings(&module),
            BTreeSet::from([(0, 2), (0, 4)])
        );
    }
}
