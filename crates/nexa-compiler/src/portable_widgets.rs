use super::*;
use nexa_ir::{
    BoolExpression, ColorExpression, Dimension, DimensionExpression, StringExpression,
};

pub(super) struct PortableRenderCtx<'a, 'b> {
    pub app_name: &'a str,
    pub states: &'a BTreeMap<String, StateInfo>,
    pub function_infos: &'a BTreeMap<String, FunctionInfo>,
    pub constants: &'a mut Vec<Constant>,
    pub functions: &'a mut Vec<FunctionBody>,
    pub output: &'a mut Vec<RenderNode>,
    pub node_ids: &'a mut BTreeSet<NodeId>,
    pub requires_abi2: &'a mut bool,
    pub requires_abi4: &'a mut bool,
    pub image_resources: &'a BTreeMap<String, PortableImageResource>,
    pub resource_descriptors: &'a mut BTreeMap<u32, ResourceDescriptor>,
    pub screens: &'a [&'a Screen],
    pub types: &'a mut PortableTypes,
    pub extractions: &'a mut ExtractionRegistry,
    pub row_indexed: bool,
    pub components: &'a [Component],
    pub scope: &'a RenderScope,
    pub mode: BindingMode,
    pub slot_sink: &'a mut Vec<StateSlot>,
    pub binding_sink: &'a mut Vec<BindingDescriptor>,
    pub used_state_ids: &'a mut BTreeSet<StateId>,
    pub used_binding_ids: &'a mut BTreeSet<BindingId>,
    pub _phantom: std::marker::PhantomData<&'b ()>,
}

impl PortableRenderCtx<'_, '_> {
    fn child_ids(&mut self, nodes: &[Node], prefix: &str) -> Result<Vec<NodeId>, PortableCompileError> {
        let mut ids = Vec::with_capacity(nodes.len());
        for (i, child) in nodes.iter().enumerate() {
            ids.push(lower_render_node(
                child,
                &format!("{prefix}[{i}]"),
                self.app_name,
                self.states,
                self.function_infos,
                self.constants,
                self.functions,
                self.output,
                self.node_ids,
                self.requires_abi2,
                self.requires_abi4,
                self.image_resources,
                self.resource_descriptors,
                self.screens,
                self.types,
                self.extractions,
                self.row_indexed,
                self.components,
                self.scope,
                self.slot_sink,
                self.binding_sink,
                self.used_state_ids,
                self.used_binding_ids,
            )?);
        }
        Ok(ids)
    }

    fn push_str(&mut self, s: &str, path: &str) -> Result<TypedNodeValue, PortableCompileError> {
        Ok(TypedNodeValue::Constant(push_constant(
            self.constants,
            Constant::String(s.to_owned()),
            path,
        )?))
    }

    fn push_f64(&mut self, v: f64, path: &str) -> Result<TypedNodeValue, PortableCompileError> {
        Ok(TypedNodeValue::Constant(push_constant(
            self.constants,
            Constant::F64(if v.is_finite() { v } else { 0.0 }),
            path,
        )?))
    }

    fn single_val(
        &mut self,
        expr: &Expr,
        expected: &Type,
        path: &str,
        bindings: &mut Vec<BindingId>,
    ) -> Result<TypedNodeValue, PortableCompileError> {
        let (val, b) = lower_single_render_value(
            expr,
            expected,
            path,
            self.states,
            self.function_infos,
            self.constants,
            self.types,
            self.extractions,
            self.scope,
        )?;
        for id in b {
            if !bindings.contains(&id) {
                bindings.push(id);
            }
        }
        Ok(val)
    }

    fn state_val(
        &mut self,
        state_name: &str,
        expected: &Type,
        path: &str,
        bindings: &mut Vec<BindingId>,
    ) -> Result<TypedNodeValue, PortableCompileError> {
        self.single_val(&Expr::State(state_name.to_owned(), expected.clone()), expected, path, bindings)
    }

    fn color_arg(
        &mut self,
        c: Option<&ColorExpression>,
        path: &str,
        bindings: &mut Vec<BindingId>,
    ) -> Result<TypedNodeValue, PortableCompileError> {
        match c {
            None => self.push_str("", path),
            Some(PropertyValue::Static(v)) => self.push_str(&encode_color_value(v), path),
            Some(PropertyValue::Dynamic(expr)) => self.single_val(expr, &Type::String, path, bindings),
        }
    }

    fn num_arg(
        &mut self,
        n: Option<&NumberExpression>,
        default: f64,
        path: &str,
        bindings: &mut Vec<BindingId>,
    ) -> Result<TypedNodeValue, PortableCompileError> {
        match n {
            None => self.push_f64(default, path),
            Some(PropertyValue::Static(v)) => self.push_f64(f64::from(*v), path),
            Some(PropertyValue::Dynamic(expr)) => {
                self.single_val(expr, &Type::Numeric(NumericType::Float64), path, bindings)
            }
        }
    }

    fn dim_arg(
        &mut self,
        d: Option<&DimensionExpression>,
        path: &str,
        bindings: &mut Vec<BindingId>,
    ) -> Result<TypedNodeValue, PortableCompileError> {
        match d {
            None => self.push_f64(-999.0, path),
            Some(PropertyValue::Static(dim)) => self.push_f64(encode_dimension_f64(*dim), path),
            Some(PropertyValue::Dynamic(expr)) => {
                self.single_val(expr, &Type::Numeric(NumericType::Float64), path, bindings)
            }
        }
    }

    fn bool_arg(
        &mut self,
        b: Option<&BoolExpression>,
        default: bool,
        path: &str,
        bindings: &mut Vec<BindingId>,
    ) -> Result<TypedNodeValue, PortableCompileError> {
        match b {
            None => Ok(TypedNodeValue::Bool(default)),
            Some(PropertyValue::Static(v)) => Ok(TypedNodeValue::Bool(*v)),
            Some(PropertyValue::Dynamic(expr)) => self.single_val(expr, &Type::Bool, path, bindings),
        }
    }

    fn str_expr_arg(
        &mut self,
        s: &StringExpression,
        path: &str,
        bindings: &mut Vec<BindingId>,
    ) -> Result<TypedNodeValue, PortableCompileError> {
        match s {
            PropertyValue::Static(v) => self.push_str(v, path),
            PropertyValue::Dynamic(expr) => self.single_val(expr, &Type::String, path, bindings),
        }
    }

    fn icon_arg(
        &mut self,
        expr: Option<&Expr>,
        path: &str,
        bindings: &mut Vec<BindingId>,
    ) -> Result<TypedNodeValue, PortableCompileError> {
        let Some(expr) = expr else {
            return self.push_str("", path);
        };
        let unwrapped = match expr {
            Expr::Located { expression, .. } => expression.as_ref(),
            other => other,
        };
        if let Expr::Icon(spec) = unwrapped {
            return self.push_str(&encode_icon_spec_string(spec), path);
        }
        self.single_val(expr, &Type::Icon, path, bindings)
    }

    fn synthesize_fn(
        &mut self,
        fn_name: String,
        parameters: Vec<nexa_ir::FunctionParameter>,
        actions: Vec<Action>,
    ) -> Result<FunctionId, PortableCompileError> {
        let path = fn_name.clone();
        synthesize_render_hook_with_params(
            fn_name,
            action_tree_has_suspension(&actions),
            parameters,
            &actions,
            &path,
            self.app_name,
            self.states,
            self.function_infos,
            self.constants,
            self.functions,
            self.types,
            self.scope,
        )
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn synthesize_state_setter(
    fn_name: &str,
    state_name: &str,
    param_ty: Type,
    param_name: &str,
    extra_actions: &[Action],
    app_name: &str,
    states: &BTreeMap<String, StateInfo>,
    function_infos: &BTreeMap<String, FunctionInfo>,
    constants: &mut Vec<Constant>,
    functions: &mut Vec<FunctionBody>,
    types: &mut PortableTypes,
    scope: &RenderScope,
    path: &str,
) -> Result<FunctionId, PortableCompileError> {
    let mut body = vec![Action::Assign {
        name: state_name.to_owned(),
        value: Expr::Local(param_name.to_owned(), param_ty.clone()),
    }];
    body.extend(extra_actions.iter().cloned());
    synthesize_render_hook_with_params(
        fn_name.to_owned(),
        action_tree_has_suspension(&body),
        vec![nexa_ir::FunctionParameter {
            name: param_name.to_owned(),
            ty: param_ty,
        }],
        &body,
        path,
        app_name,
        states,
        function_infos,
        constants,
        functions,
        types,
        scope,
    )
}

impl PortableRenderCtx<'_, '_> {
    fn resolve_state_ir_type(&mut self, state_name: &str, fallback: Type) -> Type {
        self.scope
            .locals
            .get(state_name)
            .or_else(|| self.states.get(state_name))
            .map(|info| ir_type_for_register_type(self.types, &info.register_type))
            .unwrap_or(fallback)
    }

    fn synthesize_setter(
        &mut self,
        state_name: &str,
        param_ty: Type,
        param_name: &str,
        extra_actions: &[Action],
        path: &str,
    ) -> Result<FunctionId, PortableCompileError> {
        let mut body = vec![Action::Assign {
            name: state_name.to_owned(),
            value: Expr::Local(param_name.to_owned(), param_ty.clone()),
        }];
        body.extend(extra_actions.iter().cloned());
        self.synthesize_fn(
            format!("__portable_setter::{path}::{state_name}"),
            vec![nexa_ir::FunctionParameter {
                name: param_name.to_owned(),
                ty: param_ty,
            }],
            body,
        )
    }

    fn append_style(
        &mut self,
        style: &ViewStyle,
        args: &mut Vec<TypedNodeValue>,
        bindings: &mut Vec<BindingId>,
        path: &str,
    ) -> Result<(), PortableCompileError> {
        let mut field_bindings = Vec::new();
        let spec = view_style_spec(style, path, &mut field_bindings)?;
        if let Some(style_arg) = style_argument(&spec, self.constants, path)? {
            args.push(style_arg);
        }
        let (field_args, fbindings) = lower_style_field_arguments(
            &field_bindings,
            path,
            self.states,
            self.function_infos,
            self.constants,
            self.types,
            self.extractions,
            self.mode,
            self.scope,
        )?;
        args.extend(field_args);
        for b in fbindings {
            if !bindings.contains(&b) {
                bindings.push(b);
            }
        }
        Ok(())
    }

    fn finish(
        &self,
        node_id: NodeId,
        tag: i64,
        args_body: Vec<TypedNodeValue>,
        child_slots: Vec<Vec<NodeId>>,
        bindings: Vec<BindingId>,
        functions: Vec<FunctionId>,
    ) -> RenderNode {
        let mut arguments = Vec::with_capacity(args_body.len() + 1);
        arguments.push(TypedNodeValue::I64(tag));
        arguments.extend(args_body);
        RenderNode {
            id: node_id,
            kind: BuiltinNodeKind::Other,
            arguments,
            child_slots,
            bindings,
            functions,
        }
    }
}

pub(super) fn encode_dimension_f64(dim: Dimension) -> f64 {
    match dim {
        Dimension::Fixed(v) if v.is_finite() => f64::from(v.max(0.0)),
        Dimension::Fixed(_) | Dimension::Fill => -1.0,
        Dimension::ParentFraction(f) => -10.0 - f64::from(f.clamp(0.0, 1.0)),
        Dimension::ScreenWidthFraction(f) => -20.0 - f64::from(f.clamp(0.0, 1.0)),
        Dimension::ScreenHeightFraction(f) => -30.0 - f64::from(f.clamp(0.0, 1.0)),
    }
}

pub(super) fn encode_icon_spec_string(spec: &nexa_ir::IconSpec) -> String {
    let (kind, set, name) = match &spec.source {
        IconSource::System(nexa_ir::SystemIcon::Shared(n)) => ("system".to_owned(), String::new(), n.clone()),
        IconSource::FontGlyph {
            font_family,
            font_resource,
            glyph,
            ..
        } => ("font".to_owned(), format!("{font_family}:{font_resource}"), glyph.to_string()),
    };
    let color = match &spec.color {
        Some(PropertyValue::Static(c)) => encode_color_value(c),
        _ => String::new(),
    };
    let size = spec.size.unwrap_or(0.0);
    format!("{kind}|{set}|{name}|{color}|{size}")
}

pub(super) fn lower_universal_node(
    ctx: &mut PortableRenderCtx<'_, '_>,
    node: &Node,
    node_id: NodeId,
    path: &str,
) -> Result<RenderNode, PortableCompileError> {
    let mut bindings = Vec::new();
    match node {
        Node::ScrollView {
            axis,
            hide_horizontal_scrollbar,
            hide_vertical_scrollbar,
            style,
            component_ref,
            children,
        } => {
            let axis_code = match axis {
                nexa_ir::adaptive_layout::ScrollAxis::Vertical => 0i64,
                nexa_ir::adaptive_layout::ScrollAxis::Horizontal => 1,
                nexa_ir::adaptive_layout::ScrollAxis::Both => 2,
            };
            let ref_tok = match component_ref {
                Some(r) => component_ref_render_token(r, ctx.states, ctx.scope, ctx.constants, path)?,
                None => TypedNodeValue::I64(0),
            };
            let child_ids = ctx.child_ids(children, &format!("{path}.children"))?;
            let mut args = vec![
                TypedNodeValue::I64(axis_code),
                TypedNodeValue::Bool(*hide_horizontal_scrollbar),
                TypedNodeValue::Bool(*hide_vertical_scrollbar),
                ref_tok,
            ];
            ctx.append_style(style, &mut args, &mut bindings, path)?;
            Ok(ctx.finish(node_id, 40, args, vec![child_ids], bindings, vec![]))
        }
        Node::Form {
            show_dividers,
            hide_horizontal_scrollbar,
            hide_vertical_scrollbar,
            background,
            children,
        } => {
            let bg = ctx.color_arg(background.as_ref(), path, &mut bindings)?;
            let child_ids = ctx.child_ids(children, &format!("{path}.children"))?;
            Ok(ctx.finish(
                node_id,
                41,
                vec![
                    TypedNodeValue::Bool(*show_dividers),
                    TypedNodeValue::Bool(*hide_horizontal_scrollbar),
                    TypedNodeValue::Bool(*hide_vertical_scrollbar),
                    bg,
                ],
                vec![child_ids],
                bindings,
                vec![],
            ))
        }
        Node::FormSection {
            title,
            footer,
            background,
            children,
            ..
        } => {
            let has_title = title.is_some();
            let title_arg = match title {
                Some(t) => ctx.single_val(t, &Type::String, path, &mut bindings)?,
                None => ctx.push_str("", path)?,
            };
            let has_footer = footer.is_some();
            let footer_arg = match footer {
                Some(f) => ctx.single_val(f, &Type::String, path, &mut bindings)?,
                None => ctx.push_str("", path)?,
            };
            let bg = ctx.color_arg(background.as_ref(), path, &mut bindings)?;
            let child_ids = ctx.child_ids(children, &format!("{path}.children"))?;
            Ok(ctx.finish(
                node_id,
                42,
                vec![
                    TypedNodeValue::Bool(has_title),
                    title_arg,
                    TypedNodeValue::Bool(has_footer),
                    footer_arg,
                    bg,
                ],
                vec![child_ids],
                bindings,
                vec![],
            ))
        }
        Node::ContentUnavailable {
            title,
            icon,
            description,
            title_color,
            description_color,
            icon_tint,
            background,
        } => {
            let t = ctx.single_val(title, &Type::String, path, &mut bindings)?;
            let desc = match description {
                Some(d) => ctx.single_val(d, &Type::String, path, &mut bindings)?,
                None => ctx.push_str("", path)?,
            };
            let ic = ctx.icon_arg(Some(icon), path, &mut bindings)?;
            let tc = ctx.color_arg(title_color.as_ref(), path, &mut bindings)?;
            let dc = ctx.color_arg(description_color.as_ref(), path, &mut bindings)?;
            let ict = ctx.color_arg(icon_tint.as_ref(), path, &mut bindings)?;
            let bg = ctx.color_arg(background.as_ref(), path, &mut bindings)?;
            Ok(ctx.finish(node_id, 43, vec![t, desc, ic, tc, dc, ict, bg], vec![], bindings, vec![]))
        }
        Node::Spacer { width, height } => {
            let w = ctx.dim_arg(width.as_ref(), path, &mut bindings)?;
            let h = ctx.dim_arg(height.as_ref(), path, &mut bindings)?;
            Ok(ctx.finish(node_id, 44, vec![w, h], vec![], bindings, vec![]))
        }
        Node::Divider { color, thickness } => {
            let c = ctx.color_arg(Some(color), path, &mut bindings)?;
            let t = ctx.num_arg(Some(thickness), 1.0, path, &mut bindings)?;
            Ok(ctx.finish(node_id, 45, vec![c, t], vec![], bindings, vec![]))
        }
        Node::Shape {
            shape,
            width,
            height,
            fill,
            offset_x,
            offset_y,
            ..
        } => {
            let (kind_code, radius) = match shape {
                ButtonShape::Capsule => (0i64, 0.0f64),
                ButtonShape::Circle => (1, 0.0),
                ButtonShape::Rounded(r) => (2, f64::from(*r)),
            };
            let w = ctx.num_arg(Some(width), 0.0, path, &mut bindings)?;
            let h = ctx.num_arg(Some(height), 0.0, path, &mut bindings)?;
            let f = ctx.color_arg(Some(fill), path, &mut bindings)?;
            let ox = ctx.num_arg(Some(offset_x), 0.0, path, &mut bindings)?;
            let oy = ctx.num_arg(Some(offset_y), 0.0, path, &mut bindings)?;
            let r = ctx.push_f64(radius, path)?;
            Ok(ctx.finish(
                node_id,
                46,
                vec![TypedNodeValue::I64(kind_code), r, w, h, f, ox, oy],
                vec![],
                bindings,
                vec![],
            ))
        }
        Node::Canvas {
            style,
            coordinate_width,
            coordinate_height,
            draws,
        } => {
            let cw = ctx.num_arg(coordinate_width.as_ref(), 0.0, path, &mut bindings)?;
            let ch = ctx.num_arg(coordinate_height.as_ref(), 0.0, path, &mut bindings)?;
            let mut draw_args = Vec::new();
            let encoded_draws = encode_canvas_draws(ctx, draws, &mut draw_args, &mut bindings, path)?;
            let draws_const = ctx.push_str(&encoded_draws, path)?;
            let mut args = vec![cw, ch, draws_const, TypedNodeValue::I64(draw_args.len() as i64)];
            args.extend(draw_args);
            ctx.append_style(style, &mut args, &mut bindings, path)?;
            Ok(ctx.finish(node_id, 47, args, vec![], bindings, vec![]))
        }
        Node::LinearGradient {
            start_color,
            end_color,
            direction,
            height,
        } => {
            let sc = ctx.color_arg(Some(start_color), path, &mut bindings)?;
            let ec = ctx.color_arg(Some(end_color), path, &mut bindings)?;
            let dir = match direction {
                nexa_ir::GradientDirection::TopToBottom => 0i64,
                nexa_ir::GradientDirection::BottomToTop => 1,
                nexa_ir::GradientDirection::LeadingToTrailing => 2,
                nexa_ir::GradientDirection::TrailingToLeading => 3,
            };
            let h = ctx.num_arg(Some(height), 100.0, path, &mut bindings)?;
            Ok(ctx.finish(
                node_id,
                48,
                vec![sc, ec, TypedNodeValue::I64(dir), h],
                vec![],
                bindings,
                vec![],
            ))
        }
        Node::SystemIcon {
            icon,
            description,
            size,
            tint,
        } => {
            let nexa_ir::SystemIcon::Shared(name) = icon;
            let name_arg = ctx.push_str(name, path)?;
            let desc_arg = ctx.push_str(description.as_deref().unwrap_or(""), path)?;
            let sz = ctx.num_arg(size.as_ref(), 24.0, path, &mut bindings)?;
            let t = ctx.color_arg(tint.as_ref(), path, &mut bindings)?;
            Ok(ctx.finish(node_id, 49, vec![name_arg, desc_arg, sz, t], vec![], bindings, vec![]))
        }
        Node::FontIcon {
            font_family,
            font_resource,
            glyph,
            description,
            size,
            tint,
            ..
        } => {
            let fam = ctx.push_str(font_family, path)?;
            let res = ctx.push_str(font_resource, path)?;
            let g = ctx.single_val(glyph, &Type::Numeric(NumericType::Int32), path, &mut bindings)?;
            let desc = ctx.push_str(description.as_deref().unwrap_or(""), path)?;
            let sz = ctx.num_arg(size.as_ref(), 24.0, path, &mut bindings)?;
            let t = ctx.color_arg(tint.as_ref(), path, &mut bindings)?;
            Ok(ctx.finish(node_id, 50, vec![fam, res, g, desc, sz, t], vec![], bindings, vec![]))
        }
        Node::Icon { icon } => {
            let ic = ctx.icon_arg(Some(icon), path, &mut bindings)?;
            Ok(ctx.finish(node_id, 51, vec![ic], vec![], bindings, vec![]))
        }
        Node::TextInput {
            state,
            placeholder,
            keyboard,
            secure,
            multiline,
            clearable,
            font_size,
            text_color,
            placeholder_color,
            max_length,
            component_ref,
            actions,
            on_focus,
            on_change,
            ..
        } => {
            let val = ctx.state_val(state, &Type::String, path, &mut bindings)?;
            let ph = ctx.push_str(placeholder, path)?;
            let kb = match keyboard {
                nexa_ir::KeyboardType::Text => 0i64,
                nexa_ir::KeyboardType::Number => 1,
                nexa_ir::KeyboardType::Email => 2,
                nexa_ir::KeyboardType::Phone => 3,
                nexa_ir::KeyboardType::Url => 4,
            };
            let fs = ctx.num_arg(font_size.as_ref(), 0.0, path, &mut bindings)?;
            let tc = ctx.color_arg(text_color.as_ref(), path, &mut bindings)?;
            let pc = ctx.color_arg(placeholder_color.as_ref(), path, &mut bindings)?;
            let ml = match max_length {
                Some(PropertyValue::Static(n)) => TypedNodeValue::I64(i64::from(*n)),
                _ => TypedNodeValue::I64(-1),
            };
            let cref = match component_ref {
                Some(r) => component_ref_render_token(r, ctx.states, ctx.scope, ctx.constants, path)?,
                None => TypedNodeValue::I64(0),
            };
            let (param_name, extra) = on_change
                .as_ref()
                .map(|c| (c.parameter.as_str(), c.actions.as_slice()))
                .unwrap_or(("__value", &[]));
            let setter_fn = ctx.synthesize_setter(state, Type::String, param_name, extra, path)?;
            let mut fns = vec![setter_fn];
            let mut mask = 1i64;
            if !actions.is_empty() {
                mask |= 2;
                fns.push(ctx.synthesize_fn(
                    format!("__portable_textinput_submit::{path}"),
                    vec![],
                    actions.clone(),
                )?);
            }
            if let Some(focus_actions) = on_focus {
                mask |= 4;
                fns.push(ctx.synthesize_fn(
                    format!("__portable_textinput_focus::{path}"),
                    vec![],
                    focus_actions.clone(),
                )?);
            }
            Ok(ctx.finish(
                node_id,
                52,
                vec![
                    val,
                    ph,
                    TypedNodeValue::I64(kb),
                    TypedNodeValue::Bool(*secure),
                    TypedNodeValue::Bool(*multiline),
                    TypedNodeValue::Bool(*clearable),
                    fs,
                    tc,
                    pc,
                    ml,
                    cref,
                    TypedNodeValue::I64(mask),
                ],
                vec![],
                bindings,
                fns,
            ))
        }
        Node::Switch {
            state,
            label,
            on_change,
        } => {
            let val = ctx.state_val(state, &Type::Bool, path, &mut bindings)?;
            let lbl = ctx.single_val(label, &Type::String, path, &mut bindings)?;
            let (param_name, extra) = on_change
                .as_ref()
                .map(|c| (c.parameter.as_str(), c.actions.as_slice()))
                .unwrap_or(("__value", &[]));
            let setter_fn = ctx.synthesize_setter(state, Type::Bool, param_name, extra, path)?;
            Ok(ctx.finish(node_id, 53, vec![val, lbl], vec![], bindings, vec![setter_fn]))
        }
        Node::Slider {
            state,
            min,
            max,
            step,
            tint,
            track_color,
            thumb_color,
            on_change,
            on_editing_changed,
            ..
        } => {
            let f64_ty = Type::Numeric(NumericType::Float64);
            let val = ctx.state_val(state, &f64_ty, path, &mut bindings)?;
            let min_v = match min {
                PropertyValue::Static(v) => ctx.push_f64(*v, path)?,
                PropertyValue::Dynamic(expr) => ctx.single_val(expr, &f64_ty, path, &mut bindings)?,
            };
            let max_v = match max {
                PropertyValue::Static(v) => ctx.push_f64(*v, path)?,
                PropertyValue::Dynamic(expr) => ctx.single_val(expr, &f64_ty, path, &mut bindings)?,
            };
            let step_v = match step {
                PropertyValue::Static(v) => ctx.push_f64(*v, path)?,
                PropertyValue::Dynamic(expr) => ctx.single_val(expr, &f64_ty, path, &mut bindings)?,
            };
            let t = ctx.color_arg(tint.as_ref(), path, &mut bindings)?;
            let tc = ctx.color_arg(track_color.as_ref(), path, &mut bindings)?;
            let thc = ctx.color_arg(thumb_color.as_ref(), path, &mut bindings)?;
            let (param_name, extra) = on_change
                .as_ref()
                .map(|c| (c.parameter.as_str(), c.actions.as_slice()))
                .unwrap_or(("__value", &[]));
            let setter_fn = ctx.synthesize_setter(state, f64_ty, param_name, extra, path)?;
            let mut fns = vec![setter_fn];
            let has_edit = on_editing_changed.is_some();
            if let Some(ed) = on_editing_changed {
                fns.push(ctx.synthesize_fn(
                    format!("__portable_slider_editing::{path}"),
                    vec![nexa_ir::FunctionParameter {
                        name: ed.parameter.clone(),
                        ty: Type::Bool,
                    }],
                    ed.actions.clone(),
                )?);
            }
            Ok(ctx.finish(
                node_id,
                54,
                vec![
                    val,
                    min_v,
                    max_v,
                    step_v,
                    t,
                    tc,
                    thc,
                    TypedNodeValue::I64(i64::from(u8::from(has_edit))),
                ],
                vec![],
                bindings,
                fns,
            ))
        }
        Node::ProgressBar { progress, style } => {
            let has = progress.is_some();
            let p = ctx.num_arg(progress.as_ref(), 0.0, path, &mut bindings)?;
            let tint = ctx.color_arg(style.as_ref().and_then(|s| s.tint.as_ref()), path, &mut bindings)?;
            let track = ctx.color_arg(style.as_ref().and_then(|s| s.track_color.as_ref()), path, &mut bindings)?;
            let thick = ctx.num_arg(style.as_ref().and_then(|s| s.thickness.as_ref()), 4.0, path, &mut bindings)?;
            let rad = ctx.num_arg(style.as_ref().and_then(|s| s.corner_radius.as_ref()), 2.0, path, &mut bindings)?;
            Ok(ctx.finish(
                node_id,
                55,
                vec![TypedNodeValue::Bool(has), p, tint, track, thick, rad],
                vec![],
                bindings,
                vec![],
            ))
        }
        Node::ProgressRing { progress, style } => {
            let has = progress.is_some();
            let p = ctx.num_arg(progress.as_ref(), 0.0, path, &mut bindings)?;
            let tint = ctx.color_arg(style.as_ref().and_then(|s| s.tint.as_ref()), path, &mut bindings)?;
            let track = ctx.color_arg(style.as_ref().and_then(|s| s.track_color.as_ref()), path, &mut bindings)?;
            let sz = ctx.num_arg(style.as_ref().and_then(|s| s.size.as_ref()), 24.0, path, &mut bindings)?;
            let thick = ctx.num_arg(style.as_ref().and_then(|s| s.thickness.as_ref()), 3.0, path, &mut bindings)?;
            Ok(ctx.finish(
                node_id,
                56,
                vec![TypedNodeValue::Bool(has), p, tint, track, sz, thick],
                vec![],
                bindings,
                vec![],
            ))
        }
        Node::SegmentedControl {
            items,
            state,
            tint,
            background,
            text_color,
            selected_text_color,
            ..
        } => {
            let state_ty = ctx.resolve_state_ir_type(state, Type::String);
            let val = ctx.state_val(state, &state_ty, path, &mut bindings)?;
            let items_ty = expr_result_type(items).unwrap_or_else(|| Type::Array(Box::new(Type::String)));
            let items_val = ctx.single_val(items, &items_ty, path, &mut bindings)?;
            let t = ctx.color_arg(tint.as_ref(), path, &mut bindings)?;
            let bg = ctx.color_arg(background.as_ref(), path, &mut bindings)?;
            let tc = ctx.color_arg(text_color.as_ref(), path, &mut bindings)?;
            let stc = ctx.color_arg(selected_text_color.as_ref(), path, &mut bindings)?;
            let setter_fn = ctx.synthesize_setter(state, state_ty, "__value", &[], path)?;
            Ok(ctx.finish(node_id, 57, vec![val, items_val, t, bg, tc, stc], vec![], bindings, vec![setter_fn]))
        }
        Node::Picker {
            items,
            state,
            label,
            tint,
            ..
        } => {
            let state_ty = ctx.resolve_state_ir_type(state, Type::String);
            let val = ctx.state_val(state, &state_ty, path, &mut bindings)?;
            let items_ty = expr_result_type(items).unwrap_or_else(|| Type::Array(Box::new(Type::String)));
            let items_val = ctx.single_val(items, &items_ty, path, &mut bindings)?;
            let lbl = match label {
                Some(l) => ctx.single_val(l, &Type::String, path, &mut bindings)?,
                None => ctx.push_str("", path)?,
            };
            let t = ctx.color_arg(tint.as_ref(), path, &mut bindings)?;
            let setter_fn = ctx.synthesize_setter(state, state_ty, "__value", &[], path)?;
            Ok(ctx.finish(node_id, 58, vec![val, items_val, lbl, t], vec![], bindings, vec![setter_fn]))
        }
        Node::PickerDate { props } => {
            let i64_ty = Type::Numeric(NumericType::Int64);
            let state_name = props
                .timestamp_state
                .as_deref()
                .or(props.start_timestamp_state.as_deref())
                .unwrap_or("");
            let val = if !state_name.is_empty() {
                ctx.state_val(state_name, &i64_ty, path, &mut bindings)?
            } else {
                TypedNodeValue::Constant(push_constant(ctx.constants, Constant::I64(0), path)?)
            };
            let mode_code = match props.picker_type {
                nexa_ir::PickerDateType::Date => 0i64,
                nexa_ir::PickerDateType::Time => 1,
                nexa_ir::PickerDateType::DateTime => 2,
            };
            let t = ctx.color_arg(props.tint.as_ref(), path, &mut bindings)?;
            let mut fns = Vec::new();
            if !state_name.is_empty() {
                fns.push(ctx.synthesize_setter(state_name, i64_ty, "__value", &[], path)?);
            }
            Ok(ctx.finish(node_id, 59, vec![val, TypedNodeValue::I64(mode_code), t], vec![], bindings, fns))
        }
        Node::Pressable {
            disabled,
            haptic,
            fill_max_size,
            children,
            actions,
            double_tap_actions,
            long_press_actions,
            context_menu,
            drag_parameters,
            drag_actions,
            pinch_parameter,
            pinch_actions,
            ..
        } => {
            let dis = ctx.bool_arg(Some(disabled), false, path, &mut bindings)?;
            let haptic_code = match haptic {
                None => 0i64,
                Some(nexa_ir::HapticStyle::Light) => 1,
                Some(nexa_ir::HapticStyle::Medium) => 2,
                Some(nexa_ir::HapticStyle::Heavy) => 3,
            };
            let mut mask = 0i64;
            let mut fns = Vec::new();
            if !actions.is_empty() {
                mask |= 1;
                fns.push(ctx.synthesize_fn(format!("__portable_pressable_tap::{path}"), vec![], actions.clone())?);
            }
            if !double_tap_actions.is_empty() {
                mask |= 2;
                fns.push(ctx.synthesize_fn(format!("__portable_pressable_dtap::{path}"), vec![], double_tap_actions.clone())?);
            }
            if !long_press_actions.is_empty() {
                mask |= 4;
                fns.push(ctx.synthesize_fn(format!("__portable_pressable_lp::{path}"), vec![], long_press_actions.clone())?);
            }
            if !drag_actions.is_empty() {
                mask |= 8;
                let params = drag_parameters
                    .iter()
                    .map(|p| nexa_ir::FunctionParameter {
                        name: p.clone(),
                        ty: Type::Numeric(NumericType::Float64),
                    })
                    .collect();
                fns.push(ctx.synthesize_fn(format!("__portable_pressable_drag::{path}"), params, drag_actions.clone())?);
            }
            if !pinch_actions.is_empty() {
                mask |= 16;
                let params = pinch_parameter
                    .iter()
                    .map(|p| nexa_ir::FunctionParameter {
                        name: p.clone(),
                        ty: Type::Numeric(NumericType::Float64),
                    })
                    .collect();
                fns.push(ctx.synthesize_fn(format!("__portable_pressable_pinch::{path}"), params, pinch_actions.clone())?);
            }
            let c_ids = ctx.child_ids(children, &format!("{path}.children"))?;
            let m_ids = ctx.child_ids(context_menu, &format!("{path}.contextMenu"))?;
            Ok(ctx.finish(
                node_id,
                60,
                vec![dis, TypedNodeValue::Bool(*fill_max_size), TypedNodeValue::I64(haptic_code), TypedNodeValue::I64(mask)],
                vec![c_ids, m_ids],
                bindings,
                fns,
            ))
        }
        Node::Link { url, children } => {
            let u = ctx.single_val(url, &Type::String, path, &mut bindings)?;
            let c_ids = ctx.child_ids(children, &format!("{path}.children"))?;
            Ok(ctx.finish(node_id, 61, vec![u], vec![c_ids], bindings, vec![]))
        }
        Node::Accessibility {
            label,
            hint,
            value,
            role,
            children,
        } => {
            let l = ctx.single_val(label, &Type::String, path, &mut bindings)?;
            let h = match hint {
                Some(expr) => ctx.single_val(expr, &Type::String, path, &mut bindings)?,
                None => ctx.push_str("", path)?,
            };
            let v = match value {
                Some(expr) => ctx.single_val(expr, &Type::String, path, &mut bindings)?,
                None => ctx.push_str("", path)?,
            };
            let role_code = match role {
                nexa_ir::AccessibilityRole::None => 0i64,
                nexa_ir::AccessibilityRole::Button => 1,
                nexa_ir::AccessibilityRole::Link => 2,
                nexa_ir::AccessibilityRole::Header => 3,
                nexa_ir::AccessibilityRole::Image => 4,
            };
            let c_ids = ctx.child_ids(children, &format!("{path}.children"))?;
            Ok(ctx.finish(
                node_id,
                62,
                vec![l, h, v, TypedNodeValue::I64(role_code)],
                vec![c_ids],
                bindings,
                vec![],
            ))
        }
        Node::KeyboardAware {
            dismiss,
            hide_horizontal_scrollbar,
            hide_vertical_scrollbar,
            focused_input_offset,
            toolbar,
            on_show,
            on_hide,
            children,
            ..
        } => {
            let dismiss_code = match dismiss {
                nexa_ir::KeyboardDismissMode::Interactive => 0i64,
                nexa_ir::KeyboardDismissMode::Never => 1,
            };
            let offset = ctx.num_arg(Some(focused_input_offset), 0.0, path, &mut bindings)?;
            let mut mask = 0i64;
            let mut fns = Vec::new();
            if let Some(h) = on_show {
                mask |= 1;
                fns.push(ctx.synthesize_fn(
                    format!("__portable_kbd_show::{path}"),
                    vec![nexa_ir::FunctionParameter {
                        name: h.parameter.clone(),
                        ty: infer_event_param_type(&h.actions, &h.parameter),
                    }],
                    h.actions.clone(),
                )?);
            }
            if let Some(h) = on_hide {
                mask |= 2;
                fns.push(ctx.synthesize_fn(
                    format!("__portable_kbd_hide::{path}"),
                    vec![nexa_ir::FunctionParameter {
                        name: h.parameter.clone(),
                        ty: infer_event_param_type(&h.actions, &h.parameter),
                    }],
                    h.actions.clone(),
                )?);
            }
            let c_ids = ctx.child_ids(children, &format!("{path}.children"))?;
            let tb_ids = match toolbar {
                Some(tb) => ctx.child_ids(tb, &format!("{path}.toolbar"))?,
                None => Vec::new(),
            };
            Ok(ctx.finish(
                node_id,
                63,
                vec![
                    TypedNodeValue::I64(dismiss_code),
                    TypedNodeValue::Bool(*hide_horizontal_scrollbar),
                    TypedNodeValue::Bool(*hide_vertical_scrollbar),
                    offset,
                    TypedNodeValue::I64(mask),
                ],
                vec![c_ids, tb_ids],
                bindings,
                fns,
            ))
        }
        Node::SafeAreaInset {
            plan,
            content,
            children,
        } => {
            let edge = match plan.edge {
                nexa_ir::adaptive_layout::LayoutEdge::Top => 0i64,
                nexa_ir::adaptive_layout::LayoutEdge::Bottom => 1,
                nexa_ir::adaptive_layout::LayoutEdge::Leading => 2,
                nexa_ir::adaptive_layout::LayoutEdge::Trailing => 3,
            };
            let c_ids = ctx.child_ids(children, &format!("{path}.children"))?;
            let inset_ids = ctx.child_ids(content, &format!("{path}.content"))?;
            Ok(ctx.finish(node_id, 64, vec![TypedNodeValue::I64(edge)], vec![c_ids, inset_ids], bindings, vec![]))
        }
        Node::ScrollHeader {
            plan,
            header,
            children,
        } => {
            let h = ctx.num_arg(plan.collapsed_height.as_ref(), 44.0, path, &mut bindings)?;
            let c_ids = ctx.child_ids(children, &format!("{path}.children"))?;
            let h_ids = ctx.child_ids(header, &format!("{path}.header"))?;
            Ok(ctx.finish(node_id, 65, vec![h], vec![c_ids, h_ids], bindings, vec![]))
        }
        Node::Appearance { mode, children } => {
            let mode_ty = expr_result_type(mode).unwrap_or(Type::String);
            let m = ctx.single_val(mode, &mode_ty, path, &mut bindings)?;
            let c_ids = ctx.child_ids(children, &format!("{path}.children"))?;
            Ok(ctx.finish(node_id, 66, vec![m], vec![c_ids], bindings, vec![]))
        }
        Node::Direction { config } => {
            let rtl = matches!(config.style, nexa_ir::DirectionStyle::Rtl);
            Ok(ctx.finish(node_id, 67, vec![TypedNodeValue::Bool(rtl)], vec![], bindings, vec![]))
        }
        Node::SharedTransition { id, source, child, .. } => {
            let id_arg = ctx.single_val(id, &Type::String, path, &mut bindings)?;
            let c_ids = ctx.child_ids(std::slice::from_ref(child.as_ref()), &format!("{path}.child"))?;
            Ok(ctx.finish(
                node_id,
                68,
                vec![id_arg, TypedNodeValue::Bool(*source)],
                vec![c_ids],
                bindings,
                vec![],
            ))
        }
        Node::BottomSheet {
            component_ref,
            is_presented,
            content_sized,
            content_padding,
            detents,
            show_drag_indicator,
            allows_dismissal,
            background_color,
            scrim_color,
            on_dismiss,
            children,
            ..
        } => {
            let has_pres = is_presented.is_some();
            let pres_val = match is_presented {
                Some(s) => ctx.state_val(s, &Type::Bool, path, &mut bindings)?,
                None => TypedNodeValue::Bool(false),
            };
            let pad = ctx.num_arg(Some(content_padding), 0.0, path, &mut bindings)?;
            let cref = match component_ref {
                Some(r) => component_ref_render_token(r, ctx.states, ctx.scope, ctx.constants, path)?,
                None => TypedNodeValue::I64(0),
            };
            let drag = ctx.bool_arg(Some(show_drag_indicator), true, path, &mut bindings)?;
            let allow = ctx.bool_arg(Some(allows_dismissal), true, path, &mut bindings)?;
            let bg = ctx.color_arg(background_color.as_ref(), path, &mut bindings)?;
            let scrim = ctx.color_arg(scrim_color.as_ref(), path, &mut bindings)?;
            let detents_csv = ctx.push_str(
                &detents.iter().map(|d| d.to_string()).collect::<Vec<_>>().join(","),
                path,
            )?;
            let mut fns = Vec::new();
            if let Some(s) = is_presented {
                fns.push(ctx.synthesize_setter(s, Type::Bool, "__value", on_dismiss, path)?);
            } else if !on_dismiss.is_empty() {
                fns.push(ctx.synthesize_fn(
                    format!("__portable_sheet_dismiss::{path}"),
                    vec![],
                    on_dismiss.clone(),
                )?);
            }
            let c_ids = ctx.child_ids(children, &format!("{path}.children"))?;
            Ok(ctx.finish(
                node_id,
                69,
                vec![
                    TypedNodeValue::Bool(has_pres),
                    pres_val,
                    TypedNodeValue::Bool(*content_sized),
                    pad,
                    cref,
                    drag,
                    allow,
                    bg,
                    scrim,
                    detents_csv,
                ],
                vec![c_ids],
                bindings,
                fns,
            ))
        }
        Node::Dialog {
            state,
            title,
            message,
            children,
        } => {
            let pres = ctx.state_val(state, &Type::Bool, path, &mut bindings)?;
            let t = ctx.single_val(title, &Type::String, path, &mut bindings)?;
            let m = ctx.single_val(message, &Type::String, path, &mut bindings)?;
            let setter_fn = ctx.synthesize_setter(state, Type::Bool, "__value", &[], path)?;
            let c_ids = ctx.child_ids(children, &format!("{path}.children"))?;
            Ok(ctx.finish(node_id, 70, vec![pres, t, m], vec![c_ids], bindings, vec![setter_fn]))
        }
        Node::ConfirmationDialog {
            state,
            title,
            children,
        } => {
            let pres = ctx.state_val(state, &Type::Bool, path, &mut bindings)?;
            let t = ctx.single_val(title, &Type::String, path, &mut bindings)?;
            let setter_fn = ctx.synthesize_setter(state, Type::Bool, "__value", &[], path)?;
            let c_ids = ctx.child_ids(children, &format!("{path}.children"))?;
            Ok(ctx.finish(node_id, 71, vec![pres, t], vec![c_ids], bindings, vec![setter_fn]))
        }
        Node::RefreshControl {
            state,
            children,
            actions,
        } => {
            let refreshing = ctx.state_val(state, &Type::Bool, path, &mut bindings)?;
            let setter_fn = ctx.synthesize_setter(state, Type::Bool, "__value", actions, path)?;
            let c_ids = ctx.child_ids(children, &format!("{path}.children"))?;
            Ok(ctx.finish(node_id, 72, vec![refreshing], vec![c_ids], bindings, vec![setter_fn]))
        }
        Node::AppBottomBar {
            state,
            tint,
            tabs,
            custom_bar,
            ..
        } => {
            let state_ty = ctx.resolve_state_ir_type(state, Type::Numeric(NumericType::Int32));
            let sel = if state.is_empty() {
                TypedNodeValue::I64(0)
            } else {
                ctx.state_val(state, &state_ty, path, &mut bindings)?
            };
            let t = ctx.color_arg(tint.as_ref(), path, &mut bindings)?;
            let mut args = vec![sel, t, TypedNodeValue::I64(tabs.len() as i64)];
            let mut slots = Vec::with_capacity(tabs.len() + 1);
            for (i, tab) in tabs.iter().enumerate() {
                args.push(TypedNodeValue::I64(i64::from(tab.index)));
                args.push(ctx.str_expr_arg(&tab.label, &format!("{path}.tab[{i}].label"), &mut bindings)?);
                args.push(ctx.icon_arg(tab.icon.as_ref(), &format!("{path}.tab[{i}].icon"), &mut bindings)?);
                let badge = match &tab.badge {
                    Some(b) => ctx.str_expr_arg(b, &format!("{path}.tab[{i}].badge"), &mut bindings)?,
                    None => ctx.push_str("", path)?,
                };
                args.push(badge);
                slots.push(ctx.child_ids(&tab.children, &format!("{path}.tab[{i}]"))?);
            }
            if let Some(bar) = custom_bar {
                slots.push(ctx.child_ids(bar, &format!("{path}.customBar"))?);
            }
            let mut fns = Vec::new();
            if !state.is_empty() {
                fns.push(ctx.synthesize_setter(state, state_ty, "__value", &[], path)?);
            }
            Ok(ctx.finish(node_id, 73, args, slots, bindings, fns))
        }
        Node::PagePager {
            state,
            show_indicator,
            pages,
            ..
        } => {
            let i32_ty = Type::Numeric(NumericType::Int32);
            let cur = ctx.state_val(state, &i32_ty, path, &mut bindings)?;
            let mut slots = Vec::with_capacity(pages.len());
            for (i, page) in pages.iter().enumerate() {
                slots.push(ctx.child_ids(page, &format!("{path}.page[{i}]"))?);
            }
            let setter_fn = ctx.synthesize_setter(state, i32_ty, "__value", &[], path)?;
            Ok(ctx.finish(
                node_id,
                74,
                vec![cur, TypedNodeValue::Bool(*show_indicator)],
                slots,
                bindings,
                vec![setter_fn],
            ))
        }
        Node::Toolbar { placement, children } => {
            let code = match placement {
                nexa_ir::ToolbarPlacement::Leading => 0i64,
                nexa_ir::ToolbarPlacement::Trailing => 1,
            };
            let c_ids = ctx.child_ids(children, &format!("{path}.children"))?;
            Ok(ctx.finish(node_id, 75, vec![TypedNodeValue::I64(code)], vec![c_ids], bindings, vec![]))
        }
        Node::NavigationSplitView {
            detail_visible,
            sidebar,
            detail,
        } => {
            let vis = ctx.state_val(detail_visible, &Type::Bool, path, &mut bindings)?;
            let s_ids = ctx.child_ids(sidebar, &format!("{path}.sidebar"))?;
            let d_ids = ctx.child_ids(detail, &format!("{path}.detail"))?;
            let setter_fn = ctx.synthesize_setter(detail_visible, Type::Bool, "__value", &[], path)?;
            Ok(ctx.finish(node_id, 76, vec![vis], vec![s_ids, d_ids], bindings, vec![setter_fn]))
        }
        Node::StatusBar { config } => {
            let style_code = match config.style {
                nexa_ir::StatusBarStyle::Default => 0i64,
                nexa_ir::StatusBarStyle::Light => 1,
                nexa_ir::StatusBarStyle::Dark => 2,
            };
            Ok(ctx.finish(
                node_id,
                77,
                vec![TypedNodeValue::I64(style_code), TypedNodeValue::Bool(config.hidden)],
                vec![],
                bindings,
                vec![],
            ))
        }
        Node::NavigationTitle(config) => {
            let t = match &config.title {
                Some(expr) => ctx.single_val(expr, &Type::String, path, &mut bindings)?,
                None => ctx.push_str("", path)?,
            };
            let sub = match &config.subtitle {
                Some(expr) => ctx.single_val(expr, &Type::String, path, &mut bindings)?,
                None => ctx.push_str("", path)?,
            };
            Ok(ctx.finish(node_id, 29, vec![TypedNodeValue::I64(0), t, sub], vec![], bindings, vec![]))
        }
        Node::NativeComponentCall {
            namespace,
            name,
            arguments,
            component_ref,
            children,
            event_handlers,
        } => {
            let ns = ctx.push_str(namespace, path)?;
            let nm = ctx.push_str(name, path)?;
            let cref = match component_ref {
                Some(r) => component_ref_render_token(r, ctx.states, ctx.scope, ctx.constants, path)?,
                None => TypedNodeValue::I64(0),
            };
            let mut args = vec![ns, nm, cref, TypedNodeValue::I64(arguments.len() as i64)];
            for (i, (pname, expr)) in arguments.iter().enumerate() {
                args.push(ctx.push_str(pname, path)?);
                let pty = expr_result_type(expr).unwrap_or(Type::String);
                args.push(ctx.single_val(expr, &pty, &format!("{path}.arg[{i}]"), &mut bindings)?);
            }
            let c_ids = match children {
                Some(ch) => ctx.child_ids(ch, &format!("{path}.children"))?,
                None => Vec::new(),
            };
            let mut fns = Vec::with_capacity(event_handlers.len());
            for (i, ev) in event_handlers.iter().enumerate() {
                args.push(ctx.push_str(&ev.property, path)?);
                let params = ev
                    .parameters
                    .iter()
                    .map(|p| nexa_ir::FunctionParameter {
                        name: p.clone(),
                        ty: infer_event_param_type(&ev.actions, p),
                    })
                    .collect();
                fns.push(ctx.synthesize_fn(
                    format!("__portable_native_ev::{path}::{i}"),
                    params,
                    ev.actions.clone(),
                )?);
            }
            Ok(ctx.finish(node_id, 79, args, vec![c_ids], bindings, fns))
        }
        Node::OnAppear { actions, asynchronous } => {
            let fn_id = ctx.synthesize_fn(format!("__portable_inline_appear::{path}"), vec![], actions.clone())?;
            Ok(ctx.finish(node_id, if *asynchronous { 21 } else { 20 }, vec![], vec![], bindings, vec![fn_id]))
        }
        Node::OnDisappear { actions } => {
            let fn_id = ctx.synthesize_fn(format!("__portable_inline_disappear::{path}"), vec![], actions.clone())?;
            Ok(ctx.finish(node_id, 22, vec![], vec![], bindings, vec![fn_id]))
        }
        Node::OnFocus { actions } => {
            let fn_id = ctx.synthesize_fn(format!("__portable_inline_focus::{path}"), vec![], actions.clone())?;
            Ok(ctx.finish(node_id, 23, vec![], vec![], bindings, vec![fn_id]))
        }
        Node::OnBlur { actions } => {
            let fn_id = ctx.synthesize_fn(format!("__portable_inline_blur::{path}"), vec![], actions.clone())?;
            Ok(ctx.finish(node_id, 24, vec![], vec![], bindings, vec![fn_id]))
        }
        Node::OnActive { actions } => {
            let fn_id = ctx.synthesize_fn(format!("__portable_inline_active::{path}"), vec![], actions.clone())?;
            Ok(ctx.finish(node_id, 25, vec![], vec![], bindings, vec![fn_id]))
        }
        Node::OnInactive { actions } => {
            let fn_id = ctx.synthesize_fn(format!("__portable_inline_inactive::{path}"), vec![], actions.clone())?;
            Ok(ctx.finish(node_id, 26, vec![], vec![], bindings, vec![fn_id]))
        }
        Node::OnBackground { actions } => {
            let fn_id = ctx.synthesize_fn(format!("__portable_inline_bg::{path}"), vec![], actions.clone())?;
            Ok(ctx.finish(node_id, 27, vec![], vec![], bindings, vec![fn_id]))
        }
        _ => Err(unsupported(
            path,
            node_name(node),
            "render node is outside the portable subset",
        )),
    }
}

fn encode_canvas_draws(
    ctx: &mut PortableRenderCtx<'_, '_>,
    draws: &[nexa_ir::CanvasDraw],
    dyn_args: &mut Vec<TypedNodeValue>,
    bindings: &mut Vec<BindingId>,
    path: &str,
) -> Result<String, PortableCompileError> {
    let mut parts = Vec::with_capacity(draws.len());
    for (i, draw) in draws.iter().enumerate() {
        let mut push_num = |n: &NumberExpression| -> Result<String, PortableCompileError> {
            let idx = dyn_args.len();
            dyn_args.push(ctx.num_arg(Some(n), 0.0, &format!("{path}.draw[{i}]"), bindings)?);
            Ok(format!("@{idx}"))
        };
        let s = match draw {
            nexa_ir::CanvasDraw::Circle {
                center_x,
                center_y,
                radius,
                fill,
                ..
            } => {
                let cx = push_num(center_x)?;
                let cy = push_num(center_y)?;
                let r = push_num(radius)?;
                let f = {
                    let idx = dyn_args.len();
                    dyn_args.push(ctx.color_arg(Some(fill), &format!("{path}.draw[{i}]"), bindings)?);
                    format!("@{idx}")
                };
                format!("C({cx},{cy},{r},{f})")
            }
            nexa_ir::CanvasDraw::Rectangle {
                x,
                y,
                width,
                height,
                corner_radius,
                fill,
                ..
            } => {
                let rx = push_num(x)?;
                let ry = push_num(y)?;
                let rw = push_num(width)?;
                let rh = push_num(height)?;
                let cr = match corner_radius {
                    Some(c) => push_num(c)?,
                    None => "0".to_owned(),
                };
                let f = {
                    let idx = dyn_args.len();
                    dyn_args.push(ctx.color_arg(Some(fill), &format!("{path}.draw[{i}]"), bindings)?);
                    format!("@{idx}")
                };
                format!("R({rx},{ry},{rw},{rh},{cr},{f})")
            }
            nexa_ir::CanvasDraw::Line {
                start_x,
                start_y,
                end_x,
                end_y,
                color,
                width,
            } => {
                let sx = push_num(start_x)?;
                let sy = push_num(start_y)?;
                let ex = push_num(end_x)?;
                let ey = push_num(end_y)?;
                let lw = push_num(width)?;
                let c = {
                    let idx = dyn_args.len();
                    dyn_args.push(ctx.color_arg(Some(color), &format!("{path}.draw[{i}]"), bindings)?);
                    format!("@{idx}")
                };
                format!("L({sx},{sy},{ex},{ey},{c},{lw})")
            }
            nexa_ir::CanvasDraw::Text {
                text,
                x,
                y,
                color,
                font_size,
                ..
            } => {
                let tx = push_num(x)?;
                let ty = push_num(y)?;
                let fs = match font_size {
                    Some(s) => push_num(s)?,
                    None => "14".to_owned(),
                };
                let tv = {
                    let idx = dyn_args.len();
                    dyn_args.push(ctx.single_val(text, &Type::String, &format!("{path}.draw[{i}]"), bindings)?);
                    format!("@{idx}")
                };
                let c = {
                    let idx = dyn_args.len();
                    dyn_args.push(ctx.color_arg(Some(color), &format!("{path}.draw[{i}]"), bindings)?);
                    format!("@{idx}")
                };
                format!("T({tx},{ty},{fs},{c},{tv})")
            }
            nexa_ir::CanvasDraw::Image { asset, x, y, width, height, .. } => {
                let ix = push_num(x)?;
                let iy = push_num(y)?;
                let iw = push_num(width)?;
                let ih = push_num(height)?;
                format!("I({ix},{iy},{iw},{ih},{asset})")
            }
            nexa_ir::CanvasDraw::Path { commands, fill, .. } => {
                let f = {
                    let idx = dyn_args.len();
                    dyn_args.push(ctx.color_arg(Some(fill), &format!("{path}.draw[{i}]"), bindings)?);
                    format!("@{idx}")
                };
                format!("P({},{f})", commands.len())
            }
            nexa_ir::CanvasDraw::Conditional {
                condition,
                then_draws,
                else_draws,
            } => {
                let cond = {
                    let idx = dyn_args.len();
                    dyn_args.push(ctx.bool_arg(Some(condition), false, &format!("{path}.draw[{i}]"), bindings)?);
                    format!("@{idx}")
                };
                let t_str = encode_canvas_draws(ctx, then_draws, dyn_args, bindings, path)?;
                let e_str = encode_canvas_draws(ctx, else_draws, dyn_args, bindings, path)?;
                format!("IF({cond})[{t_str}][{e_str}]")
            }
            nexa_ir::CanvasDraw::ForEach {
                collection, draws: inner, ..
            } => {
                let col_idx = dyn_args.len();
                let cty = expr_result_type(collection).unwrap_or_else(|| Type::Array(Box::new(Type::String)));
                dyn_args.push(ctx.single_val(collection, &cty, &format!("{path}.draw[{i}]"), bindings)?);
                let body_str = encode_canvas_draws(ctx, inner, dyn_args, bindings, path)?;
                format!("FE(@{col_idx})[{body_str}]")
            }
        };
        parts.push(s);
    }
    Ok(parts.join(";"))
}
