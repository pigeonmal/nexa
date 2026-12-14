use nexa_codegen::SourceWriter;
use nexa_codegen::names::state_name;
use nexa_ir::{
    Action, AutofillType, Capitalization, ColorExpression, Expr, KeyboardType, NodeKind,
    ReturnKeyType, SystemIcon, TextInputChange, TextInputFont,
};

use crate::generator::{
    colors,
    controls::render_actions,
    utils::{indent, number},
};

use crate::generator::engine::features::Features;
use crate::generator::engine::imports::ImportSet;

pub(crate) struct TextInputProps<'a> {
    pub(crate) state: &'a str,
    pub(crate) placeholder: &'a str,
    pub(crate) keyboard: KeyboardType,
    pub(crate) secure: bool,
    pub(crate) clearable: bool,
    pub(crate) multiline: bool,
    pub(crate) autofill: Option<AutofillType>,
    pub(crate) return_key: Option<ReturnKeyType>,
    pub(crate) autocorrect: Option<bool>,
    pub(crate) capitalization: Option<Capitalization>,
    pub(crate) focused: Option<&'a Expr>,
    pub(crate) component_ref: Option<&'a Expr>,
    pub(crate) max_length: Option<&'a nexa_ir::IntExpression>,
    pub(crate) font: Option<TextInputFont>,
    pub(crate) font_size: Option<&'a nexa_ir::NumberExpression>,
    pub(crate) font_family: Option<&'a str>,
    pub(crate) text_color: Option<ColorExpression>,
    pub(crate) placeholder_color: Option<ColorExpression>,
    pub(crate) min_lines: Option<i32>,
    pub(crate) max_lines: Option<i32>,
    pub(crate) searchable: bool,
    pub(crate) horizontal_padding: Option<u32>,
    pub(crate) weight_in_row: bool,
    pub(crate) actions: &'a [Action],
    pub(crate) on_focus: Option<&'a [Action]>,
    pub(crate) on_change: Option<&'a TextInputChange>,
}

pub(crate) fn imports(
    features: &Features,
    include_all_shared_primitives: bool,
    imports: &mut ImportSet,
) {
    imports.add(true, "androidx.compose.foundation.layout.fillMaxWidth");
    imports.add(true, "androidx.compose.foundation.layout.size");
    imports.add(features.uses_text_input, "androidx.compose.ui.unit.sp");
    imports.add(features.uses_text_input, "kotlinx.coroutines.flow.collect");
    imports.add(
        features.uses_text_input,
        "androidx.compose.ui.res.stringResource",
    );
    imports.add(
        features.uses_text_input,
        "androidx.compose.foundation.text.KeyboardOptions",
    );
    imports.add(
        features.uses_text_input,
        "androidx.compose.foundation.text.KeyboardActions",
    );
    imports.add(
        features.uses_text_input || include_all_shared_primitives,
        "androidx.compose.ui.focus.focusRequester",
    );
    imports.add(
        features.uses_text_input,
        "androidx.compose.ui.focus.onFocusChanged",
    );
    imports.add(
        features.uses_text_input,
        "androidx.compose.foundation.relocation.bringIntoViewRequester",
    );
    imports.add(
        features.uses_text_input,
        "androidx.compose.foundation.layout.ime",
    );
    imports.add(
        features.uses_text_input,
        "androidx.compose.ui.text.input.KeyboardCapitalization as NativeKeyboardCapitalization",
    );
    imports.add(
        features.uses_text_input,
        "androidx.compose.ui.text.input.KeyboardType as NativeKeyboardType",
    );
    imports.add(
        features.uses_text_input || features.uses_text_input_submit,
        "androidx.compose.ui.text.input.ImeAction",
    );
    imports.add(
        features.uses_text_input || features.uses_focus,
        "androidx.compose.ui.Modifier",
    );
    imports.add(
        features.uses_text_input_searchable,
        "androidx.compose.foundation.layout.fillMaxWidth",
    );
    imports.add(
        features.uses_text_input_searchable,
        "androidx.compose.foundation.layout.padding",
    );
    imports.add(
        features.uses_text_input_searchable,
        "androidx.compose.ui.unit.dp",
    );
    imports.add(
        features.uses_text_input_autofill,
        "androidx.compose.ui.autofill.ContentType",
    );
    imports.add(
        features.uses_text_input_autofill,
        "androidx.compose.ui.semantics.contentType",
    );
    imports.add(
        features.uses_text_input_autofill,
        "androidx.compose.ui.semantics.semantics",
    );
}

pub(crate) fn render_text_input(props: TextInputProps<'_>, depth: usize, out: &mut SourceWriter) {
    let text_input_contract = nexa_ir::ui_semantics::component_contract(NodeKind::TextInput);
    let primitive = text_input_contract
        .kotlin_primitive
        .expect("TextInput primitive must come from its shared component contract");
    let TextInputProps {
        state,
        placeholder,
        keyboard,
        secure,
        clearable,
        multiline,
        autofill,
        return_key,
        autocorrect,
        capitalization,
        focused,
        component_ref,
        max_length,
        font,
        font_size,
        font_family,
        text_color,
        placeholder_color,
        min_lines,
        max_lines,
        searchable,
        horizontal_padding,
        weight_in_row,
        actions,
        on_focus,
        on_change,
    } = props;
    let effective_return_key = return_key.or_else(|| {
        if searchable {
            Some(ReturnKeyType::Search)
        } else {
            (!actions.is_empty()).then_some(ReturnKeyType::Done)
        }
    });
    let dismiss_keyboard_on_submit = matches!(
        effective_return_key,
        Some(ReturnKeyType::Done | ReturnKeyType::Search | ReturnKeyType::Send)
    );
    let keyboard_controller = format!("{}KeyboardController", state_name(state));
    let focus_manager = format!("{}FocusManager", state_name(state));
    if dismiss_keyboard_on_submit {
        indent(out, depth);
        out.push_str(&format!(
            "val {keyboard_controller} = androidx.compose.ui.platform.LocalSoftwareKeyboardController.current\n"
        ));
        indent(out, depth);
        out.push_str(&format!(
            "val {focus_manager} = androidx.compose.ui.platform.LocalFocusManager.current\n"
        ));
    }
    indent(out, depth);
    out.push_str(&format!("{primitive}(\n"));
    let focused_default = text_input_contract
        .effective_bool_default("focused")
        .expect("TextInput contract must declare a boolean effective default for focused");
    let initial_focus = focused
        .map(crate::generator::engine::expressions::expression)
        .unwrap_or_else(|| focused_default.to_string());
    out.line_at(depth + 1, format_args!("initialFocus = {initial_focus},"));
    let component_ref = component_ref
        .map(crate::generator::engine::expressions::expression)
        .unwrap_or_else(|| "null".to_owned());
    out.line_at(depth + 1, format_args!("componentRef = {component_ref},"));
    out.line_at(depth + 1, format_args!("value = {},", state_name(state)));
    indent(out, depth + 1);
    out.push_str("onValueChange = { value ->\n");
    if let Some(change) = on_change {
        let updated_value = "value";
        out.line_at(
            depth + 2,
            format_args!("val {} = {}", state_name(&change.parameter), updated_value),
        );
        out.line_at(
            depth + 2,
            format_args!(
                "if ({} != {}) {{",
                state_name(&change.parameter),
                state_name(state)
            ),
        );
        out.line_at(
            depth + 3,
            format_args!("{} = {}", state_name(state), state_name(&change.parameter)),
        );
        render_actions(&change.actions, depth + 3, out);
        out.line_at(depth + 2, format_args!("}}"));
    } else {
        out.line_at(
            depth + 2,
            format_args!("{} = {}", state_name(state), "value"),
        );
    }
    out.line_at(depth + 1, format_args!("}},"));
    let placeholder = nexa_codegen::names::localization_resource_name(placeholder);
    out.line_at(
        depth + 1,
        format_args!("placeholder = stringResource(R.string.{placeholder}),"),
    );
    if searchable {
        let search_icon = SystemIcon::Shared("search".to_owned()).material_reference();
        out.line_at(
            depth + 1,
            format_args!(
                "searchable = true,\n{}searchIcon = {search_icon},",
                "    ".repeat(depth + 1)
            ),
        );
    } else {
        out.line_at(depth + 1, format_args!("searchable = false,"));
    }
    out.line_at(depth + 1, format_args!("clearable = {clearable},"));
    out.line_at(depth + 1, format_args!("secure = {secure},"));
    if weight_in_row || horizontal_padding.is_some() || !searchable {
        indent(out, depth + 1);
        out.push_str("modifier = Modifier");
        if let Some(horizontal_padding) = horizontal_padding {
            out.push_str(&format!(
                ".fillMaxWidth().padding(horizontal = {horizontal_padding}.dp)"
            ));
        } else if !weight_in_row && !searchable {
            // SwiftUI text fields take the width proposed by their parent stack.
            // Compose TextField otherwise uses a narrower intrinsic width and
            // gets centered in a Column, which makes form fields drift inward.
            out.push_str(".fillMaxWidth()");
        }
        if weight_in_row {
            out.push_str(".weight(1f)");
        }
        out.push_str(",\n");
    }
    if autofill.is_some() || on_focus.is_some() {
        indent(out, depth + 1);
        out.push_str("focusModifier = Modifier");
        if let Some(actions) = on_focus {
            out.push('\n');
            indent(out, depth + 2);
            out.push_str(".onFocusChanged { focusState ->\n");
            indent(out, depth + 3);
            out.push_str("if (focusState.isFocused) {\n");
            render_actions(actions, depth + 4, out);
            indent(out, depth + 3);
            out.push_str("}\n");
            indent(out, depth + 2);
            out.push('}');
        }
        if let Some(autofill) = autofill {
            out.push('\n');
            indent(out, depth + 2);
            out.push_str(&format!(
                ".semantics {{ contentType = {} }}",
                kotlin_autofill(autofill)
            ));
        }
        out.push_str(",\n");
    }
    let base_style = match font {
        Some(TextInputFont::Body) => {
            "androidx.compose.material3.MaterialTheme.typography.bodyLarge.copy(fontSize = 17.sp)"
                .to_owned()
        }
        Some(TextInputFont::Title3) => format!(
            "androidx.compose.material3.MaterialTheme.typography.titleMedium.copy(fontSize = {}.sp)",
            nexa_codegen::design_system::TEXT_INPUT_TITLE3_FONT_SIZE
        ),
        None => {
            "androidx.compose.material3.LocalTextStyle.current.copy(fontSize = 17.sp)".to_owned()
        }
    };
    let style_overrides = [
        font_size.map(|size| match size {
            nexa_ir::NumberExpression::Static(v) => format!("fontSize = {}.sp", number(*v)),
            nexa_ir::NumberExpression::Dynamic(_) => format!(
                "fontSize = {}.sp",
                crate::generator::engine::expressions::property_number_expression(size)
            ),
        }),
        font_family.map(|face| {
            let resource_name = nexa_codegen::names::font_resource_name(face);
            format!(
                "fontFamily = androidx.compose.ui.text.font.FontFamily(androidx.compose.ui.text.font.Font(R.font.{resource_name}, weight = androidx.compose.ui.text.font.FontWeight.Normal))"
            )
        }),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    if !style_overrides.is_empty() {
        out.line_at(
            depth + 1,
            format_args!(
                "textStyle = {base_style}.copy({}),",
                style_overrides.join(", ")
            ),
        );
    } else if font.is_some() {
        out.line_at(depth + 1, format_args!("textStyle = {base_style},"));
    }
    out.line_at(
        depth + 1,
        format_args!(
            "textColor = {},",
            text_color
                .as_ref()
                .map_or_else(|| "null".to_owned(), colors::expression_for_color)
        ),
    );
    out.line_at(
        depth + 1,
        format_args!(
            "placeholderColor = {},",
            placeholder_color
                .as_ref()
                .map_or_else(|| "null".to_owned(), colors::expression_for_color)
        ),
    );
    if let Some(max_length) = max_length {
        out.line_at(
            depth + 1,
            format_args!(
                "maxLength = {},",
                crate::generator::engine::expressions::property_int_expression(max_length)
            ),
        );
    }
    if let Some(min_lines) = min_lines {
        out.line_at(depth + 1, format_args!("minLines = {min_lines},"));
    }
    if let Some(max_lines) = max_lines {
        out.line_at(depth + 1, format_args!("maxLines = {max_lines},"));
    }
    out.line_at(depth + 1, format_args!("singleLine = {},", !multiline));
    out.line_at(
        depth + 1,
        format_args!("keyboardOptions = KeyboardOptions("),
    );
    out.line_at(
        depth + 2,
        format_args!("keyboardType = {},", kotlin_keyboard(keyboard)),
    );
    out.line_at(
        depth + 2,
        format_args!(
            "capitalization = {},",
            kotlin_capitalization(capitalization.unwrap_or(if secure {
                Capitalization::None
            } else {
                Capitalization::Sentences
            }))
        ),
    );
    if let Some(autocorrect) = autocorrect {
        out.line_at(
            depth + 2,
            format_args!("autoCorrectEnabled = {autocorrect},"),
        );
    }
    if let Some(return_key) = effective_return_key {
        out.line_at(
            depth + 2,
            format_args!("imeAction = {},", kotlin_return_key(return_key)),
        );
    }
    out.line_at(depth + 1, format_args!("),"));
    if !actions.is_empty() || dismiss_keyboard_on_submit {
        let callback = match effective_return_key.unwrap_or(ReturnKeyType::Done) {
            ReturnKeyType::Done => "onDone",
            ReturnKeyType::Search => "onSearch",
            ReturnKeyType::Send => "onSend",
            ReturnKeyType::Next => "onNext",
        };
        out.line_at(
            depth + 1,
            format_args!("keyboardActions = KeyboardActions("),
        );
        out.line_at(depth + 2, format_args!("{callback} = {{"));
        if !actions.is_empty() {
            render_actions(actions, depth + 3, out);
        }
        if dismiss_keyboard_on_submit {
            out.line_at(depth + 3, format_args!("{keyboard_controller}?.hide()"));
            out.line_at(depth + 3, format_args!("{focus_manager}.clearFocus()"));
        }
        out.line_at(depth + 2, format_args!("}},"));
        out.line_at(depth + 1, format_args!("),"));
    }
    out.push('\n');
    indent(out, depth);
    out.push(')');
}

pub(crate) fn kotlin_keyboard(keyboard: KeyboardType) -> &'static str {
    match keyboard {
        KeyboardType::Text => "NativeKeyboardType.Text",
        KeyboardType::Number => "NativeKeyboardType.Number",
        KeyboardType::Email => "NativeKeyboardType.Email",
        KeyboardType::Phone => "NativeKeyboardType.Phone",
        KeyboardType::Url => "NativeKeyboardType.Uri",
    }
}

pub(crate) fn kotlin_capitalization(capitalization: Capitalization) -> &'static str {
    match capitalization {
        Capitalization::None => "NativeKeyboardCapitalization.None",
        Capitalization::Sentences => "NativeKeyboardCapitalization.Sentences",
        Capitalization::Words => "NativeKeyboardCapitalization.Words",
        Capitalization::Characters => "NativeKeyboardCapitalization.Characters",
    }
}

pub(crate) fn kotlin_autofill(autofill: AutofillType) -> &'static str {
    match autofill {
        AutofillType::Username => "ContentType.Username",
        AutofillType::Password => "ContentType.Password",
        AutofillType::OneTimeCode => "ContentType.SmsOtpCode",
    }
}

pub(crate) fn kotlin_return_key(return_key: ReturnKeyType) -> &'static str {
    match return_key {
        ReturnKeyType::Done => "ImeAction.Done",
        ReturnKeyType::Search => "ImeAction.Search",
        ReturnKeyType::Send => "ImeAction.Send",
        ReturnKeyType::Next => "ImeAction.Next",
    }
}

#[cfg(test)]
mod tests {
    use nexa_codegen::SourceWriter;
    use nexa_ir::{Action, Color, ColorExpression, ColorValue, Expr, KeyboardType, ReturnKeyType};

    use super::{TextInputProps, render_text_input};

    #[test]
    fn custom_input_style_reaches_compose_with_registered_font_and_colors() {
        let mut output = SourceWriter::new();
        render_text_input(
            TextInputProps {
                state: "query",
                placeholder: "Search songs",
                keyboard: KeyboardType::Text,
                secure: false,
                clearable: true,
                multiline: false,
                autofill: None,
                return_key: Some(ReturnKeyType::Search),
                autocorrect: Some(false),
                capitalization: None,
                focused: None,
                component_ref: None,
                max_length: Some(&nexa_ir::IntExpression::Static(50)),
                font: None,
                font_size: Some(&nexa_ir::NumberExpression::Static(16.38)),
                font_family: Some("Gilroy-Regular"),
                text_color: Some(ColorExpression::Static(ColorValue::Static(Color {
                    red: 255,
                    green: 255,
                    blue: 255,
                    alpha: 255,
                }))),
                placeholder_color: Some(ColorExpression::Static(ColorValue::Static(Color {
                    red: 159,
                    green: 159,
                    blue: 159,
                    alpha: 255,
                }))),
                min_lines: None,
                max_lines: None,
                searchable: false,
                horizontal_padding: None,
                weight_in_row: false,
                actions: &[],
                on_focus: None,
                on_change: None,
            },
            0,
            &mut output,
        );

        let source = output.as_str();
        assert!(source.contains("fontSize = 16.38.sp"));
        assert!(source.contains("R.font.gilroy_regular"));
        assert!(source.contains("textColor = Color(0xFFFFFFFF)"));
        assert!(source.contains("placeholderColor = Color(0xFF9F9F9F)"));
        assert!(source.contains("clearable = true"));
    }

    #[test]
    fn searchable_input_emits_a_native_search_affordance_and_dismisses_on_search() {
        let mut output = SourceWriter::new();
        render_text_input(
            TextInputProps {
                state: "query",
                placeholder: "Search items",
                keyboard: KeyboardType::Text,
                secure: false,
                clearable: false,
                multiline: false,
                autofill: None,
                return_key: None,
                autocorrect: None,
                capitalization: None,
                focused: None,
                component_ref: None,
                max_length: None,
                font: None,
                font_size: None,
                font_family: None,
                text_color: None,
                placeholder_color: None,
                min_lines: None,
                max_lines: None,
                searchable: true,
                horizontal_padding: None,
                weight_in_row: false,
                actions: &[],
                on_focus: None,
                on_change: None,
            },
            0,
            &mut output,
        );

        assert!(output.as_str().contains("NexaTextInputPrimitive("));
        assert!(output.as_str().contains("searchable = true"));
        assert!(output.as_str().contains("searchIcon = Icons.Filled.Search"));
        assert!(output.as_str().contains("imeAction = ImeAction.Search"));
        assert!(
            output
                .as_str()
                .contains("nexa_queryKeyboardController?.hide()")
        );
        assert!(
            output
                .as_str()
                .contains("nexa_queryFocusManager.clearFocus()")
        );
    }

    #[test]
    fn initial_focus_and_focus_event_are_independent_of_app_focus_state() {
        let focus_actions = [Action::Assign {
            name: "didFocus".to_owned(),
            value: Expr::Bool(true),
        }];
        let mut output = SourceWriter::new();
        render_text_input(
            TextInputProps {
                state: "query",
                placeholder: "Search",
                keyboard: KeyboardType::Text,
                secure: false,
                clearable: false,
                multiline: false,
                autofill: None,
                return_key: None,
                autocorrect: None,
                capitalization: None,
                focused: Some(&Expr::Bool(true)),
                component_ref: None,
                max_length: None,
                font: None,
                font_size: None,
                font_family: None,
                text_color: None,
                placeholder_color: None,
                min_lines: None,
                max_lines: None,
                searchable: false,
                horizontal_padding: None,
                weight_in_row: false,
                actions: &[],
                on_focus: Some(&focus_actions),
                on_change: None,
            },
            0,
            &mut output,
        );

        let source = output.as_str();
        assert!(source.contains(".onFocusChanged { focusState ->"));
        assert!(source.contains("if (focusState.isFocused) {"));
        assert!(source.contains("nexa_didFocus = true"));
        assert!(source.contains("initialFocus = true"));
        assert!(!source.contains("HasNativeFocus"));
        assert!(!source.contains("nexa_focused ="));
    }

    #[test]
    fn done_submission_hides_the_android_keyboard_but_next_keeps_it_open() {
        let action = [Action::Expression(Expr::Bool(true))];
        let mut done_output = SourceWriter::new();
        render_text_input(
            TextInputProps {
                state: "message",
                placeholder: "Message",
                keyboard: KeyboardType::Text,
                secure: false,
                clearable: false,
                multiline: false,
                autofill: None,
                return_key: Some(ReturnKeyType::Done),
                autocorrect: None,
                capitalization: None,
                focused: None,
                component_ref: None,
                max_length: None,
                font: None,
                font_size: None,
                font_family: None,
                text_color: None,
                placeholder_color: None,
                min_lines: None,
                max_lines: None,
                searchable: false,
                horizontal_padding: None,
                weight_in_row: false,
                actions: &action,
                on_focus: None,
                on_change: None,
            },
            0,
            &mut done_output,
        );
        assert!(done_output.as_str().contains(
            "val nexa_messageKeyboardController = androidx.compose.ui.platform.LocalSoftwareKeyboardController.current"
        ));
        assert!(
            done_output
                .as_str()
                .contains("nexa_messageKeyboardController?.hide()")
        );

        let mut next_output = SourceWriter::new();
        render_text_input(
            TextInputProps {
                state: "email",
                placeholder: "Email",
                keyboard: KeyboardType::Email,
                secure: false,
                clearable: false,
                multiline: false,
                autofill: None,
                return_key: Some(ReturnKeyType::Next),
                autocorrect: None,
                capitalization: None,
                focused: None,
                component_ref: None,
                max_length: None,
                font: None,
                font_size: None,
                font_family: None,
                text_color: None,
                placeholder_color: None,
                min_lines: None,
                max_lines: None,
                searchable: false,
                horizontal_padding: None,
                weight_in_row: false,
                actions: &action,
                on_focus: None,
                on_change: None,
            },
            0,
            &mut next_output,
        );
        assert!(next_output.as_str().contains("onNext = {"));
        assert!(!next_output.as_str().contains("KeyboardController?.hide()"));
        assert!(!next_output.as_str().contains("FocusManager.clearFocus()"));
    }
}
