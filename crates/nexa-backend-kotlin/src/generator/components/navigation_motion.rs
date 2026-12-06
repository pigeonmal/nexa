use nexa_codegen::SourceWriter;
use nexa_ir::{AnimationSpec, Module, NavigationTransitionPreset, walk::IrVisitor};

use crate::generator::utils::kotlin_string;

pub(crate) fn motion_expression(
    transition: Option<NavigationTransitionPreset>,
    animation: Option<AnimationSpec>,
) -> Option<String> {
    if transition.is_none() && animation.is_none() {
        return None;
    }
    let mut fields = Vec::new();
    if let Some(transition) = transition {
        let preset = match transition {
            NavigationTransitionPreset::Native => "Native",
            NavigationTransitionPreset::Fade => "Fade",
            NavigationTransitionPreset::Slide => "Slide",
            NavigationTransitionPreset::Zoom => "Zoom",
        };
        fields.push(format!("preset = {}", kotlin_string(preset)));
    }
    match animation {
        Some(AnimationSpec::Spring { response, damping }) => {
            let physics = nexa_codegen::animation::spring_physics(response, damping);
            fields.push("spring = true".to_owned());
            fields.push(format!("springDamping = {damping}f"));
            fields.push(format!("springStiffness = {}f", physics.stiffness));
        }
        Some(AnimationSpec::Tween {
            duration,
            delay,
            easing,
        }) => {
            fields.push(format!(
                "durationMillis = {}",
                (duration * 1000.0).round() as u32
            ));
            fields.push(format!("delayMillis = {}", (delay * 1000.0).round() as u32));
            fields.push(format!(
                "easing = {}",
                super::controls::kotlin_easing(easing)
            ));
        }
        Some(AnimationSpec::EaseIn) => fields.push(format!(
            "easing = {}",
            super::controls::kotlin_easing(nexa_ir::AnimationEasing::EaseIn)
        )),
        Some(AnimationSpec::EaseOut) => fields.push(format!(
            "easing = {}",
            super::controls::kotlin_easing(nexa_ir::AnimationEasing::EaseOut)
        )),
        Some(AnimationSpec::EaseInOut) => fields.push(format!(
            "easing = {}",
            super::controls::kotlin_easing(nexa_ir::AnimationEasing::EaseInOut)
        )),
        Some(AnimationSpec::Linear) => fields.push(format!(
            "easing = {}",
            super::controls::kotlin_easing(nexa_ir::AnimationEasing::Linear)
        )),
        None => {}
    }
    Some(format!("NexaNavigationMotion({})", fields.join(", ")))
}

pub(crate) fn render_host_arguments(
    module: &Module,
    transition: Option<NavigationTransitionPreset>,
    animation: Option<AnimationSpec>,
    depth: usize,
    out: &mut SourceWriter,
) {
    let local_overrides = module_has_local_overrides(module);
    if !local_overrides
        && transition.is_none_or(|value| value == NavigationTransitionPreset::Native)
        && animation.is_none()
    {
        return;
    }
    let default_motion = motion_expression(transition, animation)
        .unwrap_or_else(|| "NexaNavigationMotion.native()".to_owned());
    out.line_at(depth, format_args!("enterTransition = {{ (nexaNavigationMotionRegistry.motionFor(targetState)?.resolve({default_motion}) ?: {default_motion}).enter(pop = false) }},"));
    out.line_at(depth, format_args!("exitTransition = {{ (nexaNavigationMotionRegistry.motionFor(targetState)?.resolve({default_motion}) ?: {default_motion}).exit(pop = false) }},"));
    out.line_at(depth, format_args!("popEnterTransition = {{ (nexaNavigationMotionRegistry.motionFor(initialState)?.resolve({default_motion}) ?: {default_motion}).enter(pop = true) }},"));
    out.line_at(depth, format_args!("popExitTransition = {{ (nexaNavigationMotionRegistry.motionFor(initialState)?.resolve({default_motion}) ?: {default_motion}).exit(pop = true) }},"));
}

fn module_has_local_overrides(module: &Module) -> bool {
    struct MotionVisitor(bool);
    impl nexa_ir::walk::IrVisitor for MotionVisitor {
        fn visit_node(&mut self, node: &nexa_ir::Node) {
            if let nexa_ir::Node::NavigationLink {
                transition,
                animation,
                ..
            } = node
            {
                self.0 |= transition.is_some() || animation.is_some();
            }
            nexa_ir::walk::walk_node_children(node, self);
        }

        fn visit_action(&mut self, action: &nexa_ir::Action) {
            if let nexa_ir::Action::NavigationPush {
                transition,
                animation,
                ..
            } = action
            {
                self.0 |= transition.is_some() || animation.is_some();
            }
            nexa_ir::walk::walk_action_children(action, self);
        }
    }
    let mut visitor = MotionVisitor(false);
    visitor.visit_nodes(&module.body);
    for screen in &module.screens {
        visitor.visit_nodes(&screen.body);
        for actions in [
            screen.on_appear.as_deref(),
            screen.on_disappear.as_deref(),
            screen.on_focus.as_deref(),
            screen.on_blur.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            visitor.visit_actions(actions);
        }
    }
    for component in &module.components {
        visitor.visit_nodes(&component.body);
        for actions in [
            component.on_appear.as_deref(),
            component.on_disappear.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            visitor.visit_actions(actions);
        }
    }
    visitor.0
}

pub(crate) fn render_support(out: &mut SourceWriter) {
    out.push_str(
        r#"
internal data class NexaNavigationMotion(
    val preset: String? = null,
    val spring: Boolean? = null,
    val springDamping: Float? = null,
    val springStiffness: Float? = null,
    val durationMillis: Int? = null,
    val delayMillis: Int? = null,
    val easing: androidx.compose.animation.core.Easing? = null,
) {
    companion object {
        fun native() = NexaNavigationMotion(preset = "Native")
    }

    fun resolve(fallback: NexaNavigationMotion) = NexaNavigationMotion(
        preset = preset ?: fallback.preset,
        spring = spring ?: fallback.spring,
        springDamping = springDamping ?: fallback.springDamping,
        springStiffness = springStiffness ?: fallback.springStiffness,
        durationMillis = durationMillis ?: fallback.durationMillis,
        delayMillis = delayMillis ?: fallback.delayMillis,
        easing = easing ?: fallback.easing,
    )

    private fun floatSpec(): androidx.compose.animation.core.FiniteAnimationSpec<Float> = if (spring == true) {
        androidx.compose.animation.core.spring(dampingRatio = springDamping ?: 0.82f, stiffness = springStiffness ?: 400f)
    } else {
        androidx.compose.animation.core.tween(durationMillis = durationMillis ?: 300, delayMillis = delayMillis ?: 0, easing = easing ?: androidx.compose.animation.core.FastOutSlowInEasing)
    }

    private fun offsetSpec(): androidx.compose.animation.core.FiniteAnimationSpec<androidx.compose.ui.unit.IntOffset> = if (spring == true) {
        androidx.compose.animation.core.spring(dampingRatio = springDamping ?: 0.82f, stiffness = springStiffness ?: 400f)
    } else {
        androidx.compose.animation.core.tween(durationMillis = durationMillis ?: 300, delayMillis = delayMillis ?: 0, easing = easing ?: androidx.compose.animation.core.FastOutSlowInEasing)
    }

    private fun hasCustomTiming() = spring != null || durationMillis != null || delayMillis != null || easing != null

    fun enter(pop: Boolean): androidx.compose.animation.EnterTransition = when (preset ?: "Native") {
        "Native" -> androidx.compose.animation.fadeIn(
            animationSpec = if (hasCustomTiming()) floatSpec() else androidx.compose.animation.core.tween(durationMillis = 700)
        )
        "Slide" -> androidx.compose.animation.slideInHorizontally(
            initialOffsetX = { fullWidth -> if (pop) -fullWidth else fullWidth }, animationSpec = offsetSpec()
        )
        "Zoom" -> androidx.compose.animation.fadeIn(animationSpec = floatSpec()) +
            androidx.compose.animation.scaleIn(initialScale = if (pop) 0.94f else 0.88f, animationSpec = floatSpec())
        else -> androidx.compose.animation.fadeIn(animationSpec = floatSpec())
    }

    fun exit(pop: Boolean): androidx.compose.animation.ExitTransition = when (preset ?: "Native") {
        "Native" -> androidx.compose.animation.fadeOut(
            animationSpec = if (hasCustomTiming()) floatSpec() else androidx.compose.animation.core.tween(durationMillis = 700)
        )
        "Slide" -> androidx.compose.animation.slideOutHorizontally(
            targetOffsetX = { fullWidth -> if (pop) fullWidth else -fullWidth }, animationSpec = offsetSpec()
        )
        "Zoom" -> androidx.compose.animation.fadeOut(animationSpec = floatSpec()) +
            androidx.compose.animation.scaleOut(targetScale = if (pop) 0.88f else 0.94f, animationSpec = floatSpec())
        else -> androidx.compose.animation.fadeOut(animationSpec = floatSpec())
    }
}

internal class NexaNavigationMotionRegistry {
    var pending: NexaNavigationMotion? = null
    private val byEntry = androidx.compose.runtime.mutableStateMapOf<String, NexaNavigationMotion>()

    fun recordTop(controller: androidx.navigation.NavHostController) {
        val motion = pending ?: return
        controller.currentBackStackEntry?.id?.let { byEntry[it] = motion }
        pending = null
    }

    fun motionFor(entry: androidx.navigation.NavBackStackEntry): NexaNavigationMotion? = byEntry[entry.id]

    fun forget(entryId: String) {
        byEntry.remove(entryId)
    }
}

internal val LocalNexaNavigationMotionRegistry =
    androidx.compose.runtime.staticCompositionLocalOf<NexaNavigationMotionRegistry?> { null }
"#,
    );
}
