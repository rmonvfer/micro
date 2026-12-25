use super::actions::walk_workspace;
use super::*;
use crate::commands::Applied;
use crate::event::Action;
use micro_types::AssistantMessage;
use micro_types::StopReason;
use micro_types::Usage;

fn app() -> App {
    App::new(&[], TuiOptions::default())
}

fn type_text(app: &mut App, text: &str) {
    app.handle(Action::Insert(text.to_string()));
}

/// The text of every notice in the transcript, oldest first.
fn rendered_notices(app: &App) -> Vec<String> {
    app.transcript
        .entries()
        .iter()
        .filter_map(|entry| match entry {
            crate::transcript::Entry::Notice { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn inspection_items_open_a_detail_before_escape_closes_the_overlay() {
    let mut app = app();
    app.open_inspection(
        "Session bill".to_string(),
        "summary".to_string(),
        vec![
            InspectionItem {
                label: "turn 1".to_string(),
                detail: "first".to_string(),
            },
            InspectionItem {
                label: "turn 2".to_string(),
                detail: "second".to_string(),
            },
        ],
    );

    app.handle(Action::MoveDown);
    app.handle(Action::Submit);
    let (_, _, _, _, selected, detail_open, _) = app.inspection().unwrap();
    assert_eq!(selected, 1);
    assert!(detail_open);

    app.handle(Action::Cancel);
    assert!(!app.inspection().unwrap().5);
    app.handle(Action::Cancel);
    assert!(app.inspection().is_none());
}

#[test]
fn inspection_navigation_stops_at_the_last_item() {
    let mut app = app();
    let items = (0..40)
        .map(|index| InspectionItem {
            label: format!("turn {index}"),
            detail: format!("detail {index}"),
        })
        .collect();
    app.open_inspection("Session bill".to_string(), "summary".to_string(), items);

    for _ in 0..100 {
        app.handle(Action::MoveDown);
    }

    let (_, _, items, _, selected, detail_open, _) = app.inspection().expect("still open");
    assert_eq!(selected, items.len() - 1);
    assert!(!detail_open);
}

fn transcript_text(app: &mut App) -> String {
    app.set_frame(60, 24);
    app.refresh_lines();
    app.lines()
        .iter()
        .flat_map(|line| line.spans.iter())
        .map(|span| span.content.as_ref())
        .collect()
}

#[test]
fn submitting_queues_the_prompt_and_empties_the_editor() {
    let mut app = app();
    type_text(&mut app, "explain this");
    app.handle(Action::Submit);

    assert!(app.editor.is_empty());
    assert_eq!(app.take_submission().as_deref(), Some("explain this"));
    assert_eq!(app.take_submission(), None);
}

#[test]
fn an_empty_prompt_submits_nothing() {
    let mut app = app();
    app.handle(Action::Submit);
    type_text(&mut app, "   ");
    app.handle(Action::Submit);
    assert_eq!(app.take_submission(), None);
}

#[test]
fn a_slash_opens_the_command_menu_and_typing_narrows_it() {
    let mut app = app();
    type_text(&mut app, "/");
    assert_eq!(
        app.menu().map(|menu| menu.items().len()),
        Some(micro_commands::commands().len())
    );

    type_text(&mut app, "c");
    let names: Vec<String> = app
        .menu()
        .unwrap()
        .items()
        .iter()
        .map(|item| item.value.clone())
        .collect();
    assert_eq!(
        names,
        vec![
            "clone",
            "changelog",
            "copy",
            "compact",
            "clear",
            "cwd",
            "mcp"
        ]
    );
}

#[test]
fn a_loaded_skill_is_offered_by_the_slash_menu() {
    let mut app = App::new(
        &[],
        TuiOptions {
            extension_commands: vec![crate::menu::MenuItem {
                value: "review-changes".to_string(),
                description: "skill — Review the current changes.".to_string(),
                raw: None,
            }],
            ..Default::default()
        },
    );

    type_text(&mut app, "/review");

    let item = app.menu().unwrap().items().first().unwrap();
    assert_eq!(item.value, "review-changes");
    assert!(item.description.starts_with("skill —"));
}

#[test]
fn the_menu_closes_on_escape_without_touching_the_prompt() {
    let mut app = app();
    type_text(&mut app, "/mo");
    assert!(app.menu().is_some());

    app.handle(Action::Cancel);
    assert!(app.menu().is_none());
    assert_eq!(app.editor.text(), "/mo", "the text is left as typed");
}

#[test]
fn the_arrows_move_the_menu_rather_than_the_prompt() {
    let mut app = app();
    type_text(&mut app, "/c");
    assert_eq!(app.menu().unwrap().selected(), 0);

    app.handle(Action::MoveDown);
    assert_eq!(app.menu().unwrap().selected(), 1);
    app.handle(Action::MoveUp);
    assert_eq!(app.menu().unwrap().selected(), 0);
    assert_eq!(app.scroll(), 0, "the transcript did not scroll");
}

#[test]
fn enter_takes_the_highlighted_command_instead_of_submitting() {
    let mut app = app();
    type_text(&mut app, "/c");
    app.handle(Action::MoveDown);
    app.handle(Action::Submit);

    assert_eq!(
        app.editor.text(),
        "/changelog ",
        "the second of the /c commands"
    );
    assert_eq!(app.queued(), 0, "committing is not submitting");
    assert!(app.menu().is_none(), "the space closed the menu");
}

#[test]
fn tab_takes_the_highlighted_command_too() {
    let mut app = app();
    type_text(&mut app, "/mo");
    app.handle(Action::Tab);
    assert_eq!(app.editor.text(), "/model ");
}

fn watch_autocomplete(app: &mut App, triggers: &[&str]) {
    let (request, _answered) = crate::ui::UiRequest::for_test(
        "watch_autocomplete",
        "",
        None,
        triggers.iter().map(|trigger| trigger.to_string()).collect(),
    );
    app.ask_question(request);
}

/// A trigger character nobody registered opens nothing, the way `@` would if nothing under it
/// named a file.
#[test]
fn an_unregistered_trigger_opens_nothing() {
    let mut app = app();
    type_text(&mut app, "#tag");
    assert!(app.menu().is_none());
}

/// A registered trigger opens the menu empty and queues the `getSuggestions` question the event
/// loop owes the extension.
#[test]
fn a_registered_trigger_opens_an_empty_menu_and_queues_a_suggestion_request() {
    let mut app = app();
    watch_autocomplete(&mut app, &["#"]);
    type_text(&mut app, "#tag");

    assert!(app.menu().unwrap().items().is_empty());
    let request = app
        .take_pending_suggestion_request()
        .expect("a suggestion request");
    assert_eq!(request.prefix, "#tag");
    assert_eq!(request.cursor_line, 0);
    assert_eq!(request.cursor_col, 4);
    assert!(
        app.take_pending_suggestion_request().is_none(),
        "taken once"
    );
}

/// What `getSuggestions` answers lands in the menu the reader is still looking at, shown by its
/// label.
#[test]
fn an_extension_answer_fills_the_open_menu() {
    let mut app = app();
    watch_autocomplete(&mut app, &["#"]);
    type_text(&mut app, "#tag");
    app.take_pending_suggestion_request();

    app.apply_extension_suggestions(
        "#tag",
        vec![serde_json::json!({ "value": "v1", "label": "#tagged" })],
    );

    let items = app.menu().unwrap().items();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].value, "#tagged");
}

/// An answer for a prefix the reader has since typed past does not land on the menu that
/// replaced it.
#[test]
fn a_stale_extension_answer_is_ignored() {
    let mut app = app();
    watch_autocomplete(&mut app, &["#"]);
    type_text(&mut app, "#tag");

    app.apply_extension_suggestions(
        "#ta",
        vec![serde_json::json!({ "value": "v1", "label": "stale" })],
    );

    assert!(app.menu().unwrap().items().is_empty());
}

/// Enter on an extension's own item queues `applyCompletion` instead of committing a fixed
/// splice.
#[test]
fn enter_on_an_extension_item_queues_apply_completion_instead_of_submitting() {
    let mut app = app();
    watch_autocomplete(&mut app, &["#"]);
    type_text(&mut app, "#tag");
    app.apply_extension_suggestions(
        "#tag",
        vec![serde_json::json!({ "value": "v1", "label": "#tagged" })],
    );

    app.handle(Action::Submit);

    assert_eq!(
        app.editor.text(),
        "#tag",
        "nothing is written until applyCompletion answers"
    );
    assert_eq!(app.queued(), 0);
    let request = app
        .take_pending_completion_request()
        .expect("a completion request");
    assert_eq!(request.prefix, "#tag");
    assert_eq!(
        request.item,
        serde_json::json!({ "value": "v1", "label": "#tagged" })
    );
}

/// What `applyCompletion` answers replaces the buffer and places the cursor exactly where it
/// says to, and closes the menu.
#[test]
fn apply_extension_completion_writes_what_was_answered() {
    let mut app = app();
    watch_autocomplete(&mut app, &["#"]);
    type_text(&mut app, "#tag");
    app.apply_extension_suggestions(
        "#tag",
        vec![serde_json::json!({ "value": "v1", "label": "#tagged" })],
    );
    app.handle(Action::Submit);
    app.take_pending_completion_request();

    app.apply_extension_completion(vec!["#tagged ".to_string()], 0, 8);

    assert_eq!(app.editor.text(), "#tagged ");
    assert_eq!(app.editor.cursor(), (0, 8));
    assert!(app.menu().is_none());
}

#[test]
fn tab_indents_when_no_command_is_being_typed() {
    let mut app = app();
    type_text(&mut app, "plain");
    app.handle(Action::Tab);
    assert_eq!(app.editor.text(), "plain\t");
}

/// Committing replaces what was typed toward the command, not the whole prompt: an argument
/// already written stays where it is.
#[test]
fn committing_keeps_what_follows_the_cursor() {
    let mut app = app();
    type_text(&mut app, "/mo");
    app.handle(Action::Tab);
    assert_eq!(app.editor.text(), "/model ");
}

/// Whitespace before the slash neither hides the command menu nor is lost on committing.
#[test]
fn a_command_after_leading_whitespace_still_completes() {
    let mut app = app();
    type_text(&mut app, "  /mo");
    assert!(app.menu().is_some());
    app.handle(Action::Tab);
    assert_eq!(app.editor.text(), "  /model ");
}

#[test]
fn a_command_that_matches_nothing_closes_the_menu_and_still_submits() {
    let mut app = app();
    type_text(&mut app, "/zzzz");
    assert!(app.menu().is_none());

    app.handle(Action::Submit);
    assert_eq!(
        app.take_submission().as_deref(),
        Some("/zzzz"),
        "dispatch decides it is unknown, not the menu"
    );
}

#[test]
fn submitting_a_command_leaves_no_menu_behind() {
    let mut app = app();
    type_text(&mut app, "/help");
    app.handle(Action::Submit);
    assert!(app.menu().is_none());
    assert_eq!(app.take_submission().as_deref(), Some("/help"));
}

fn app_choosing() -> App {
    let mut app = app();
    app.open_picker(micro_commands::Picker::new(
        "Select a model",
        vec![
            micro_commands::PickerItem::new("opus-5", "200k", "/model opus-5"),
            micro_commands::PickerItem::new("sonnet-5", "200k", "/model sonnet-5"),
            micro_commands::PickerItem::new("gemini-2.5-pro", "1M", "/model gemini"),
        ],
    ));
    app
}

#[test]
fn a_picker_filters_on_typing_rather_than_reaching_the_prompt() {
    let mut app = app_choosing();
    app.handle(Action::Insert("gem".into()));

    assert_eq!(app.picker().unwrap().query(), "gem");
    assert_eq!(app.picker().unwrap().matches().len(), 1);
    assert!(app.editor.is_empty(), "typing did not reach the input");

    app.handle(Action::Backspace);
    assert_eq!(app.picker().unwrap().query(), "ge");
}

#[test]
fn choosing_queues_the_line_the_item_carries() {
    let mut app = app_choosing();
    app.handle(Action::MoveDown);
    app.handle(Action::Submit);

    assert!(app.picker().is_none());
    assert_eq!(app.take_submission().as_deref(), Some("/model sonnet-5"));
}

#[test]
fn a_picker_is_dismissed_by_escape() {
    let mut app = app_choosing();
    app.handle(Action::Cancel);
    assert!(app.picker().is_none());
    assert_eq!(app.queued(), 0);
}

#[test]
fn a_key_prompt_collects_without_echoing_and_hands_the_key_over() {
    let mut app = app();
    app.open_key_prompt("anthropic".into(), vec!["ANTHROPIC_API_KEY".into()]);
    app.handle(Action::Insert("sk-secret".into()));

    assert!(app.editor.is_empty());
    assert_eq!(app.key_prompt().unwrap().len(), 9);

    app.handle(Action::Submit);
    let (provider, key) = app.take_key_prompt().expect("a key was typed");
    assert_eq!(provider, "anthropic");
    assert_eq!(key, "sk-secret");
    assert!(app.key_prompt().is_none());
}

#[test]
fn an_empty_key_prompt_hands_nothing_over() {
    let mut app = app();
    app.open_key_prompt("anthropic".into(), Vec::new());
    app.handle(Action::Submit);
    assert!(app.take_key_prompt().is_none());
    assert!(app.key_prompt().is_some(), "it is still waiting");

    app.handle(Action::Cancel);
    assert!(app.key_prompt().is_none());
}

#[test]
fn a_replaced_conversation_rebuilds_the_scrollback() {
    let mut app = app();
    app.transcript.push_user("before");
    assert!(transcript_text(&mut app).contains("before"));

    app.apply_result(Applied::Conversation {
        draft: None,
        model: None,
        messages: Vec::new(),
        note: Some("cleared".into()),
    });

    let text = transcript_text(&mut app);
    assert!(!text.contains("before"), "the old conversation is gone");
    assert!(text.contains("cleared"));
}

#[test]
fn a_note_from_the_host_leaves_the_conversation_alone() {
    let mut app = app();
    app.transcript.push_user("kept");
    app.apply_result(Applied::note("now on claude-opus-5"));

    let text = transcript_text(&mut app);
    assert!(text.contains("kept"));
    assert!(text.contains("now on claude-opus-5"));
}

/// An attached image rides in front of the text, which is the order every provider expects, and
/// is handed over exactly once.
#[test]
fn an_attached_image_goes_with_the_next_prompt() {
    let mut app = app();
    app.attachments.push(ContentBlock::Image {
        data: "AAAA".into(),
        mime_type: "image/png".into(),
    });
    assert_eq!(app.attachments(), 1);

    let Message::User { content, .. } = app.begin_turn("what is this") else {
        panic!("a prompt is a user message");
    };
    assert!(matches!(content[0], ContentBlock::Image { .. }));
    assert_eq!(content[1].as_text(), "what is this");
    assert_eq!(app.attachments(), 0, "handed over exactly once");

    let Message::User { content, .. } = app.begin_turn("and this") else {
        panic!("a prompt is a user message");
    };
    assert_eq!(content.len(), 1, "the image did not ride twice");
}

#[test]
fn a_prompt_is_remembered_and_can_be_recalled() {
    let mut app = app();
    for index in 0..20 {
        app.transcript.push_user(format!("message number {index}"));
    }
    app.begin_turn("the first thing asked");
    app.set_frame(60, 24);
    app.set_viewport(10);
    app.refresh_lines();

    app.handle(Action::MoveUp);
    assert_eq!(app.editor.text(), "the first thing asked");
    assert_eq!(
        app.scroll(),
        0,
        "the arrow went to history, not the transcript"
    );
}

#[test]
fn interrupting_an_empty_prompt_twice_leaves() {
    let mut app = app();

    assert_eq!(app.handle(Action::Interrupt), Outcome::Handled);
    assert_eq!(app.handle(Action::Interrupt), Outcome::Quit);
}

/// Typing something in between takes the question back, so a stray press cannot combine with a
/// later one to close the session.
#[test]
fn a_press_between_the_two_takes_the_question_back() {
    let mut app = app();

    assert_eq!(app.handle(Action::Interrupt), Outcome::Handled);
    app.handle(Action::Insert("a".into()));
    app.handle(Action::Interrupt);
    assert_eq!(
        app.handle(Action::Interrupt),
        Outcome::Handled,
        "the count starts again"
    );
}

/// What is written is cleared before anything else is considered.
#[test]
fn interrupting_clears_the_prompt_before_it_stops_anything() {
    let mut app = app();
    type_text(&mut app, "half written");
    assert_eq!(app.handle(Action::Interrupt), Outcome::Handled);
    assert!(app.editor.is_empty());

    assert_eq!(app.handle(Action::Interrupt), Outcome::Handled);
    assert_eq!(app.handle(Action::Interrupt), Outcome::Quit);
}

#[test]
fn interrupting_a_running_turn_marks_it_rather_than_clearing() {
    let mut app = app();
    app.busy("thinking");
    assert_eq!(app.handle(Action::Interrupt), Outcome::Interrupt);
    assert!(app.is_interrupting());
    assert!(app.is_running(), "it has not stopped yet");

    app.finish_turn(true);
    assert!(!app.is_running());
}

#[test]
fn a_follow_up_queues_behind_the_turn_in_flight() {
    let mut app = app();
    app.busy("thinking");
    type_text(&mut app, "and then this");
    app.handle(Action::QueueFollowUp);

    assert_eq!(app.queued(), 1);
    assert!(app.editor.is_empty());
    assert_eq!(app.take_submission().as_deref(), Some("and then this"));
}

#[test]
fn dequeue_pulls_the_last_queued_prompt_back_into_the_editor() {
    let mut app = app();
    type_text(&mut app, "first");
    app.handle(Action::Submit);
    type_text(&mut app, "second");
    app.handle(Action::Submit);

    app.handle(Action::Dequeue);
    assert_eq!(app.editor.text(), "second");
    assert_eq!(app.queued(), 1);
}

/// A line the interface asked for itself goes out before anything the user typed: it is the
/// answer to a key they just pressed.
#[test]
fn an_injected_line_goes_before_a_queued_prompt() {
    let mut app = app();
    type_text(&mut app, "typed");
    app.handle(Action::Submit);
    app.queue_line("/model");

    assert_eq!(app.take_submission().as_deref(), Some("/model"));
    assert_eq!(app.take_submission().as_deref(), Some("typed"));
}

#[test]
fn cycling_reasoning_effort_reports_the_new_level() {
    let mut app = app();
    assert_eq!(
        app.handle(Action::CycleThinking),
        Outcome::ThinkingChanged(ThinkingLevel::Minimal)
    );
    assert_eq!(app.thinking, ThinkingLevel::Minimal);
    assert_eq!(thinking_name(app.thinking), "minimal");
}

#[test]
fn scrolling_stops_at_both_ends() {
    let mut app = app();
    for index in 0..40 {
        app.transcript.push_user(format!("prompt number {index}"));
    }
    app.set_frame(60, 24);
    app.set_viewport(10);
    app.refresh_lines();

    app.handle(Action::PageDown);
    assert_eq!(app.scroll(), 0, "the end is as far forward as it goes");

    for _ in 0..100 {
        app.handle(Action::PageUp);
    }
    let furthest = app.lines().len() - 10;
    assert_eq!(
        app.scroll(),
        furthest,
        "the start is as far back as it goes"
    );
}

#[test]
/// The wheel scrolls the conversation; the arrows belong to the input and its history.
fn the_wheel_scrolls_the_conversation_and_the_arrows_leave_it() {
    let mut app = app();
    for index in 0..40 {
        app.transcript.push_user(format!("prompt number {index}"));
    }
    app.set_frame(60, 24);
    app.set_viewport(10);
    app.refresh_lines();

    app.handle(Action::ScrollUp);
    assert_eq!(app.scroll(), 3);
    app.handle(Action::ScrollUp);
    assert_eq!(app.scroll(), 6);

    app.handle(Action::MoveUp);
    app.handle(Action::MoveDown);
    assert_eq!(app.scroll(), 6);

    app.handle(Action::ScrollDown);
    assert_eq!(app.scroll(), 3);
}

#[test]
fn a_typed_prompt_still_browses_history() {
    let mut app = app();
    app.begin_turn("the first thing asked");
    type_text(&mut app, "half written");

    app.handle(Action::MoveUp);
    assert_eq!(app.editor.text(), "the first thing asked");
    assert_eq!(app.scroll(), 0, "typing kept the arrows in history");
}

#[test]
fn arrows_with_a_menu_open_still_choose_from_it() {
    let mut app = app();
    type_text(&mut app, "/c");

    app.handle(Action::MoveDown);
    assert_eq!(app.menu().unwrap().selected(), 1);
    app.handle(Action::MoveUp);
    assert_eq!(app.menu().unwrap().selected(), 0);
}

/// Someone reading back through the conversation stays where they are when an answer arrives
/// beneath them.
#[test]
fn arriving_content_does_not_move_what_is_being_read() {
    let mut app = app();
    for index in 0..40 {
        app.transcript.push_user(format!("prompt number {index}"));
    }
    app.set_frame(60, 24);
    app.set_viewport(10);
    app.refresh_lines();
    app.handle(Action::PageUp);

    let reading = app.scroll();
    let before: String = app.lines()[app.lines().len() - reading - 10]
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();

    app.transcript.push_user("something new");
    app.refresh_lines();

    let after: String = app.lines()[app.lines().len() - app.scroll() - 10]
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert_eq!(before, after, "the same line is still at the top");
}

#[test]
fn focus_moves_between_tool_results_and_opens_them() {
    let mut app = app();
    app.apply_event(AgentEvent::ToolStart {
        id: "call_1".into(),
        name: "read".into(),
        arguments: serde_json::json!({ "path": "src/main.rs" }),
    });
    app.apply_event(AgentEvent::ToolEnd {
        id: "call_1".into(),
        name: "read".into(),
        output: (0..40).map(|n| format!("line {n}\n")).collect(),
        is_error: false,
    });

    assert_eq!(app.handle(Action::FocusNext), Outcome::Handled);
    let focused = app.transcript.tool_positions()[0];
    assert_eq!(app.focus, Some(focused));

    app.handle(Action::ToggleFocused);
    assert!(!app.transcript.any_collapsed(), "the result opened");
}

#[test]
fn the_conversation_state_counts_what_is_on_screen() {
    let mut app = app();
    app.transcript.push_user("one");
    app.transcript.push_user("two");
    assert_eq!(app.conversation_state().message_count, 2);
}

#[test]
fn copying_with_nothing_to_copy_says_so() {
    let mut app = app();
    app.copy_last_answer();
    assert!(transcript_text(&mut app).contains("No agent messages to copy yet."));
}

#[test]
fn the_last_answer_is_what_gets_copied() {
    let mut app = app();
    app.transcript = Transcript::from_messages(&[Message::Assistant(AssistantMessage {
        charged: None,
        content: vec![ContentBlock::text("the answer")],
        provider: "openrouter".into(),
        model: "gemini-3-pro".into(),
        usage: Usage::default(),
        stop_reason: StopReason::Stop,
        error: None,
        timestamp: 0,
    })]);
    assert_eq!(app.transcript.last_answer().as_deref(), Some("the answer"));
}

#[test]
fn a_long_conversation_redraws_only_what_changed() {
    let conversation = |count: usize| {
        let mut app = App::new(&[], TuiOptions::default());
        for n in 0..count {
            app.transcript.push_user(format!("prompt {n}"));
            app.apply_event(AgentEvent::ToolStart {
                id: format!("c{n}"),
                name: "edit".into(),
                arguments: serde_json::json!({
                    "path": format!("src/f{n}.rs"),
                    "old_string": "one\ntwo\nthree\n",
                    "new_string": "one\ntwo!\nthree\n",
                }),
            });
            app.apply_event(AgentEvent::ToolEnd {
                id: format!("c{n}"),
                name: "edit".into(),
                output: "Edited".into(),
                is_error: false,
            });
        }
        app.set_frame(100, 40);
        app.refresh_lines();
        app
    };

    let mut short = conversation(5);
    let mut long = conversation(80);
    assert!(
        long.lines().len() > short.lines().len() * 5,
        "the long conversation really is longer"
    );

    let update = |app: &mut App, count: usize| {
        app.apply_event(AgentEvent::ToolUpdate {
            id: format!("c{}", count - 1),
            name: "edit".into(),
            output: "still going".into(),
        });
        let started = std::time::Instant::now();
        app.refresh_lines();
        started.elapsed()
    };

    let _ = update(&mut short, 5);
    let _ = update(&mut long, 80);
    let mut brief_samples = Vec::with_capacity(20);
    let mut lengthy_samples = Vec::with_capacity(20);
    for _ in 0..20 {
        brief_samples.push(update(&mut short, 5));
        lengthy_samples.push(update(&mut long, 80));
    }
    brief_samples.sort_unstable();
    lengthy_samples.sort_unstable();
    let brief = brief_samples[brief_samples.len() / 2];
    let lengthy = lengthy_samples[lengthy_samples.len() / 2];

    assert!(
        lengthy < brief * 8,
        "redrawing a conversation of 80 took {lengthy:?} (median) against {brief:?} (median) for one of 5, \
             which means it is being drawn again from the beginning"
    );
}

#[test]
fn a_bash_line_joins_the_conversation_where_it_was_run() {
    let mut app = app();
    app.push_bash("ls -la", true);
    assert!(transcript_text(&mut app).contains("! ls -la"));
}

#[test]
fn a_command_kept_back_is_marked_as_one() {
    let mut app = app();
    app.push_bash("cat ~/.ssh/config", false);
    assert!(transcript_text(&mut app).contains("!! cat ~/.ssh/config"));
}

#[test]
fn the_arrow_keys_stop_at_the_edge_of_the_prompt() {
    let mut app = app();
    type_text(&mut app, "abc");
    for _ in 0..10 {
        app.handle(Action::MoveLeft);
    }
    assert_eq!(app.editor.cursor(), (0, 0));

    for _ in 0..10 {
        app.handle(Action::MoveRight);
    }
    assert_eq!(app.editor.cursor(), (0, 3));
}

/// Up at the top of a multi-line prompt moves through the rows before it reaches back for what
/// was sent earlier.
#[test]
fn moving_up_walks_the_prompt_before_the_history() {
    let mut app = app();
    app.set_frame(60, 24);
    app.begin_turn("an earlier prompt");
    type_text(&mut app, "second line");
    app.handle(Action::Newline);
    type_text(&mut app, "third line");

    app.handle(Action::MoveUp);
    assert!(
        app.editor.text().contains("second line"),
        "still in the prompt"
    );
    app.handle(Action::MoveUp);
    app.handle(Action::MoveUp);
    assert_eq!(app.editor.text(), "an earlier prompt");
}

/// A trailing backslash continues the line instead of sending it.
#[test]
fn a_trailing_backslash_continues_the_line() {
    let mut app = app();
    type_text(&mut app, "first\\");
    app.handle(Action::Submit);

    assert_eq!(app.take_submission(), None, "nothing was sent");
    assert_eq!(app.editor.text(), "first\n");
}

#[test]
fn escape_backs_out_of_one_thing_at_a_time() {
    let mut app = app();
    for index in 0..40 {
        app.transcript.push_user(format!("prompt number {index}"));
    }
    app.set_frame(60, 24);
    app.set_viewport(10);
    app.refresh_lines();

    type_text(&mut app, "/mo");
    app.handle(Action::Cancel);
    assert!(app.menu().is_none(), "the menu goes first");

    app.handle(Action::PageUp);
    assert!(app.scroll() > 0);
    app.handle(Action::Cancel);
    assert_eq!(app.scroll(), 0, "then where the reader had scrolled to");
}

#[test]
fn jump_to_char_moves_the_cursor_instead_of_typing() {
    let mut app = app();
    type_text(&mut app, "alpha beta");
    app.handle(Action::MoveLineStart);

    app.handle(Action::ArmJump { forward: true });
    app.handle(Action::Insert("b".into()));

    assert_eq!(app.editor.text(), "alpha beta", "the key was not typed");
    assert_eq!(app.editor.cursor().1, 6, "the cursor moved to it");
}

#[test]
fn the_theme_can_be_changed_without_touching_the_conversation() {
    let mut app = app();
    app.transcript.push_user("kept");
    app.set_theme(Theme::light());

    assert_eq!(app.theme.name, Theme::light().name);
    assert!(transcript_text(&mut app).contains("kept"));
}

#[test]
fn the_model_label_follows_a_swap() {
    let mut app = app();
    app.set_model_label("google/gemini-3-pro".into());
    assert_eq!(app.model_id(), "google/gemini-3-pro");
}

/// Reasoning is hidden until it is asked for, and asking rewraps the transcript.
#[test]
fn thinking_can_be_shown_and_hidden() {
    let mut app = app();
    assert!(!app.show_thinking);
    app.handle(Action::ToggleThinking);
    assert!(app.show_thinking);
    app.handle(Action::ToggleThinking);
    assert!(!app.show_thinking);
}

#[test]
fn a_streamed_answer_lands_in_the_transcript() {
    let mut app = app();
    app.apply_event(AgentEvent::MessageDelta {
        event: micro_types::StreamEvent::TextDelta {
            index: 0,
            delta: "half an ".into(),
        },
    });
    app.apply_event(AgentEvent::MessageDelta {
        event: micro_types::StreamEvent::TextDelta {
            index: 0,
            delta: "answer".into(),
        },
    });
    assert!(transcript_text(&mut app).contains("half an answer"));
}

/// Wrapping is the most expensive thing a frame does, so it is not redone when nothing that
/// affects it has changed.
#[test]
fn the_wrapped_transcript_is_kept_between_frames() {
    let mut app = app();
    app.transcript.push_user("something to wrap");
    app.set_frame(60, 24);
    app.refresh_lines();
    let key = app.cache.shape;

    app.refresh_lines();
    assert_eq!(
        app.cache.shape, key,
        "nothing changed, so nothing rewrapped"
    );

    app.set_frame(40, 24);
    app.refresh_lines();
    assert_ne!(app.cache.shape, key, "a new width wraps again");
}

fn app_with(settings: Preferences) -> App {
    App::new(
        &[],
        TuiOptions {
            settings,
            ..TuiOptions::default()
        },
    )
}

#[test]
fn hiding_thinking_starts_it_folded_away() {
    assert!(
        !app_with(Preferences {
            hide_thinking: true,
            ..Preferences::default()
        })
        .show_thinking
    );

    assert!(
        app_with(Preferences {
            hide_thinking: false,
            ..Preferences::default()
        })
        .show_thinking
    );
}

#[test]
fn blocking_images_refuses_to_attach_one() {
    let mut app = app_with(Preferences {
        block_images: true,
        ..Preferences::default()
    });
    app.handle(Action::PasteImage);

    assert_eq!(app.attachments(), 0);
    assert!(transcript_text(&mut app).contains("Images are turned off in /settings."));
}

#[test]
fn turning_warnings_off_leaves_them_unsaid() {
    let mut app = app_with(Preferences {
        warnings: false,
        ..Preferences::default()
    });
    app.warn("something worth knowing");
    assert!(!transcript_text(&mut app).contains("something worth knowing"));

    let mut app = app_with(Preferences {
        warnings: true,
        ..Preferences::default()
    });
    app.warn("something worth knowing");
    assert!(transcript_text(&mut app).contains("something worth knowing"));
}

#[test]
fn double_escape_clears_written_input() {
    let mut app = app_with(Preferences {
        double_escape: crate::commands::DoubleEscape::Tree,
        ..Preferences::default()
    });
    type_text(&mut app, "discard this");

    app.handle(Action::Cancel);
    app.handle(Action::Cancel);

    assert!(app.editor.is_empty());
    assert_eq!(app.take_submission(), None);
}

#[test]
fn a_second_escape_does_what_the_setting_says() {
    let mut app = app_with(Preferences {
        double_escape: crate::commands::DoubleEscape::Tree,
        ..Preferences::default()
    });
    app.handle(Action::Cancel);
    app.handle(Action::Cancel);
    assert_eq!(app.take_submission().as_deref(), Some("/tree"));

    let mut app = app_with(Preferences {
        double_escape: crate::commands::DoubleEscape::None,
        ..Preferences::default()
    });
    app.handle(Action::Cancel);
    app.handle(Action::Cancel);
    assert_eq!(app.take_submission(), None);
}

#[test]
fn a_follow_up_can_interrupt_instead_of_waiting() {
    let mut app = app_with(Preferences {
        follow_up_interrupts: true,
        ..Preferences::default()
    });
    app.busy("thinking");
    type_text(&mut app, "instead, do this");
    assert_eq!(app.handle(Action::QueueFollowUp), Outcome::Interrupt);
    assert!(app.is_interrupting());
    assert_eq!(app.queued(), 1);
}

#[test]
fn the_menu_offers_as_many_rows_as_asked_for() {
    let app = app_with(Preferences {
        autocomplete_max_items: 3,
        ..Preferences::default()
    });
    assert_eq!(app.menu_rows(), 3);
}

/// A terminal that can draw images still does not when the reader would rather it did not.
#[test]
fn turning_images_off_stops_them_being_drawn() {
    let app = app_with(Preferences {
        show_images: false,
        ..Preferences::default()
    });
    assert!(app.images.is_none());
}

#[test]
fn a_cache_miss_is_only_reported_when_asked_for() {
    let mut app = app_with(Preferences {
        cache_miss_notices: false,
        ..Preferences::default()
    });
    app.answers = 1;
    app.report_cache_miss(1);
    assert!(!transcript_text(&mut app).contains("Cache miss"));
}

/// A credential is handed over only once enter has been pressed on it, so a key that is still
/// being typed is never sent anywhere.
#[test]
fn a_key_is_only_handed_over_once_it_is_finished() {
    let mut app = app();
    app.open_key_prompt("openrouter".into(), Vec::new());
    app.handle(Action::Insert("sk-or".into()));
    assert!(app.take_key_prompt().is_none(), "still being typed");

    app.handle(Action::Backspace);
    assert_eq!(app.key_prompt().unwrap().len(), 4);
    app.handle(Action::Submit);
    assert_eq!(
        app.take_key_prompt(),
        Some(("openrouter".to_string(), "sk-o".to_string()))
    );
}

#[test]
fn queued_prompts_come_back_in_the_order_they_were_written() {
    let mut app = app();
    for line in ["first", "second", "third"] {
        type_text(&mut app, line);
        app.handle(Action::Submit);
    }
    assert_eq!(app.queued(), 3);
    assert_eq!(app.take_submission().as_deref(), Some("first"));
    assert_eq!(app.take_submission().as_deref(), Some("second"));
    assert_eq!(app.take_submission().as_deref(), Some("third"));
    assert_eq!(app.queued(), 0);
}

/// A conversation shorter than the screen has nowhere to scroll to.
#[test]
fn a_short_conversation_does_not_scroll() {
    let mut app = app();
    app.transcript.push_user("one line");
    app.set_frame(60, 24);
    app.set_viewport(20);
    app.refresh_lines();

    app.handle(Action::PageUp);
    assert_eq!(app.scroll(), 0);
}

/// Making the window taller cannot leave the reader scrolled past the start.
#[test]
fn a_taller_window_pulls_the_reader_back_inside_the_conversation() {
    let mut app = app();
    for index in 0..30 {
        app.transcript.push_user(format!("prompt number {index}"));
    }
    app.set_frame(60, 24);
    app.set_viewport(5);
    app.refresh_lines();
    for _ in 0..50 {
        app.handle(Action::PageUp);
    }
    assert!(app.scroll() > 0);

    app.set_viewport(1000);
    assert_eq!(app.scroll(), 0);
}

/// The menu belongs to what is being typed, so finishing the command word closes it.
#[test]
fn the_menu_closes_once_the_command_word_is_finished() {
    let mut app = app();
    type_text(&mut app, "/model");
    assert!(app.menu().is_some());
    type_text(&mut app, " ");
    assert!(app.menu().is_none(), "an argument is not a command");
}

/// A menu only belongs to the first line: a slash further down is text.
#[test]
fn a_slash_on_a_later_line_is_not_a_command() {
    let mut app = app();
    type_text(&mut app, "look at");
    app.handle(Action::Newline);
    type_text(&mut app, "/etc/hosts");
    assert!(app.menu().is_none());
}

#[test]
fn a_resize_makes_the_next_frame_wrap_again() {
    let mut app = app();
    app.transcript.push_user("something to wrap");
    app.set_frame(60, 24);
    app.refresh_lines();
    assert!(app.cache.shape.is_some());

    app.handle(Action::Resize);
    assert!(app.cache.shape.is_none(), "the next frame rewraps");
}

#[test]
fn browsing_history_walks_back_through_what_was_sent() {
    let mut app = app();
    for index in 0..20 {
        app.transcript.push_user(format!("message number {index}"));
    }
    app.begin_turn("first thing");
    app.begin_turn("second thing");
    app.set_frame(60, 24);
    app.set_viewport(10);
    app.refresh_lines();

    app.handle(Action::MoveUp);
    assert_eq!(app.editor.text(), "second thing");
    app.handle(Action::MoveUp);
    assert_eq!(app.editor.text(), "first thing");
    app.handle(Action::MoveDown);
    assert_eq!(app.editor.text(), "second thing");
}

#[test]
fn the_conversation_is_written_out_where_it_was_asked_for() {
    let mut app = app();
    app.workspace = std::env::temp_dir().join(format!("micro-export-{}", std::process::id()));
    std::fs::create_dir_all(&app.workspace).unwrap();
    app.transcript.push_user("a question");

    app.export(Some("conversation.md"));
    let written = std::fs::read_to_string(app.workspace.join("conversation.md")).unwrap();
    assert!(written.contains("## Prompt\n\na question"), "{written}");
    assert!(transcript_text(&mut app).contains("Exported to"));
}

#[test]
fn an_export_that_cannot_be_written_says_so() {
    let mut app = app();
    app.workspace = std::path::PathBuf::from("/nowhere-that-exists");
    app.export(Some("conversation.md"));
    assert!(transcript_text(&mut app).contains("Could not export the conversation"));
}

/// Reasoning effort is marked on the input's rules, so each level has its own colour.
#[test]
fn every_reasoning_level_has_its_own_colour() {
    let mut app = app();
    let mut seen = Vec::new();
    for _ in 0..7 {
        seen.push(app.thinking_color());
        app.handle(Action::CycleThinking);
    }
    assert_eq!(app.thinking, ThinkingLevel::Off, "seven steps wraps around");

    let mut unique = seen.clone();
    unique.dedup();
    assert_eq!(
        unique.len(),
        4,
        "levels share the available thinking colours"
    );
}

/// Cycling steps through only the levels the model offers.
#[test]
fn cycling_skips_the_levels_the_model_does_not_offer() {
    let mut app = app();
    app.set_thinking_levels(vec![
        ThinkingLevel::Low,
        ThinkingLevel::High,
        ThinkingLevel::XHigh,
    ]);
    app.set_thinking(ThinkingLevel::Low);

    let mut seen = Vec::new();
    for _ in 0..3 {
        match app.handle(Action::CycleThinking) {
            Outcome::ThinkingChanged(level) => seen.push(level),
            other => panic!("expected a level, got {other:?}"),
        }
    }
    assert_eq!(
        seen,
        [
            ThinkingLevel::High,
            ThinkingLevel::XHigh,
            ThinkingLevel::Low
        ]
    );
}

/// A model that cannot reason keeps its level, says why, and leaves thinking off the footer.
#[test]
fn a_model_that_cannot_reason_is_not_cycled() {
    let mut app = app();
    app.set_thinking_levels(vec![ThinkingLevel::Off]);

    assert_eq!(app.handle(Action::CycleThinking), Outcome::Handled);
    assert_eq!(app.thinking, ThinkingLevel::Off);
    assert!(!app.supports_thinking());
    assert!(transcript_text(&mut app).contains("Current model does not support thinking"));
}

/// An extension asking for a level the model lacks gets the nearest one it offers.
#[test]
fn an_extension_setting_an_unoffered_level_gets_the_nearest_offered_one() {
    let mut app = app();
    app.set_thinking_levels(vec![
        ThinkingLevel::Off,
        ThinkingLevel::Low,
        ThinkingLevel::High,
    ]);

    ask(&mut app, "set_thinking_level", "xhigh", None, Vec::new());
    assert_eq!(app.take_submission().as_deref(), Some("/thinking high"));

    ask(&mut app, "set_thinking_level", "medium", None, Vec::new());
    assert_eq!(app.take_submission().as_deref(), Some("/thinking high"));
}

#[test]
fn a_turn_reports_that_it_is_running_and_what_it_is_doing() {
    let mut app = app();
    assert!(!app.is_running());
    assert_eq!(app.activity(), "working");

    app.begin_turn("do the thing");
    assert!(app.is_running());
    assert_eq!(app.activity(), "thinking");
    assert!(!app.is_interrupting());

    app.busy("compacting");
    assert_eq!(app.activity(), "compacting");
    app.idle();
    assert!(!app.is_running());
}

#[test]
fn sending_a_prompt_returns_to_the_end_of_the_conversation() {
    let mut app = app();
    for index in 0..40 {
        app.transcript.push_user(format!("prompt number {index}"));
    }
    app.set_frame(60, 24);
    app.set_viewport(10);
    app.refresh_lines();
    app.handle(Action::PageUp);
    assert!(app.scroll() > 0);

    type_text(&mut app, "the next thing");
    app.handle(Action::Submit);
    assert_eq!(app.scroll(), 0);
}

#[test]
fn the_usage_a_command_is_told_about_is_what_the_answers_cost() {
    let mut app = app();
    app.transcript = Transcript::from_messages(&[Message::Assistant(AssistantMessage {
        charged: None,
        content: vec![ContentBlock::text("done")],
        provider: "openrouter".into(),
        model: "gemini-3-pro".into(),
        usage: Usage {
            input: 100,
            output: 20,
            cache_read: 5,
            cache_write: 3,
        },
        stop_reason: StopReason::Stop,
        error: None,
        timestamp: 0,
    })]);

    let state = app.conversation_state();
    assert_eq!(state.message_count, 1);
    assert_eq!(state.usage.input, 100);
    assert_eq!(state.usage.output, 20);
}

#[test]
fn a_byte_count_reads_as_a_size() {
    assert_eq!(human_size(512), "512 B");
    assert_eq!(human_size(2048), "2 KB");
    assert_eq!(human_size(5 * 1_048_576), "5.0 MB");
}

/// Build a request the way an extension's ask arrives, hand it to `ask_question`, and read back
/// whatever it answered.
fn ask(
    app: &mut App,
    method: &str,
    title: &str,
    detail: Option<&str>,
    options: Vec<&str>,
) -> serde_json::Value {
    let (request, mut answered) = crate::ui::UiRequest::for_test(
        method,
        title,
        detail.map(str::to_string),
        options.into_iter().map(str::to_string).collect(),
    );
    app.ask_question(request);
    answered.try_recv().expect("ask_question answers at once")
}

/// The same, from a named extension, so what it leaves behind can be attributed to it.
fn ask_from(
    app: &mut App,
    extension: &str,
    method: &str,
    title: &str,
    detail: Option<&str>,
    options: Vec<&str>,
) -> serde_json::Value {
    let (request, mut answered) = crate::ui::UiRequest::for_test_from(
        Some(extension.to_string()),
        method,
        title,
        detail.map(str::to_string),
        options.into_iter().map(str::to_string).collect(),
    );
    app.ask_question(request);
    answered.try_recv().expect("ask_question answers at once")
}

/// A refresh that kept the prompt cache warm is announced only to whoever asked for cache
/// notices.
#[test]
fn a_cache_refresh_is_announced_with_cache_notices_on() {
    let mut app = app();
    ask(
        &mut app,
        "cache_warmed",
        "Cache warmed: $0.030",
        None,
        vec![],
    );
    assert!(rendered_notices(&app).is_empty());

    app.settings.cache_miss_notices = true;
    ask(
        &mut app,
        "cache_warmed",
        "Cache warmed: $0.030",
        None,
        vec![],
    );
    assert_eq!(rendered_notices(&app), vec!["Cache warmed: $0.030"]);
}

/// Letting an extension go takes back everything it drew.
#[test]
fn deactivating_an_extension_takes_back_only_what_it_drew() {
    let mut app = app();
    ask_from(
        &mut app,
        "/x/leaving.ts",
        "set_widget",
        "mine",
        None,
        vec!["a line"],
    );
    ask_from(
        &mut app,
        "/x/leaving.ts",
        "set_status",
        "mine",
        Some("busy"),
        Vec::new(),
    );
    ask_from(
        &mut app,
        "/x/leaving.ts",
        "set_header",
        "",
        None,
        vec!["a header"],
    );
    ask_from(
        &mut app,
        "/x/leaving.ts",
        "set_footer",
        "",
        None,
        vec!["a footer"],
    );
    ask_from(
        &mut app,
        "/x/staying.ts",
        "set_widget",
        "theirs",
        None,
        vec!["still here"],
    );
    ask_from(
        &mut app,
        "/x/staying.ts",
        "set_status",
        "theirs",
        Some("fine"),
        Vec::new(),
    );

    assert_eq!(app.widgets.len(), 2);
    assert_eq!(app.extension_status.len(), 2);
    assert!(app.header_override().is_some());
    assert!(app.footer_override().is_some());

    ask_from(
        &mut app,
        "/x/leaving.ts",
        "deactivate_extension",
        "/x/leaving.ts",
        None,
        vec!["gone-tool"],
    );

    assert!(!app.widgets.contains_key("mine"));
    assert!(
        app.widgets.contains_key("theirs"),
        "another extension's widget stays"
    );
    assert!(!app.extension_status.contains_key("mine"));
    assert_eq!(
        app.extension_status.get("theirs").map(String::as_str),
        Some("fine")
    );
    assert!(app.header_override().is_none());
    assert!(app.footer_override().is_none());
    assert_eq!(app.take_retired_tools(), vec!["gone-tool".to_string()]);
    assert!(
        app.take_retired_tools().is_empty(),
        "taken once, so they are removed once"
    );
}

#[test]
fn an_abort_question_interrupts_a_running_turn_and_says_so() {
    let mut app = app();
    app.busy("thinking");
    assert!(!app.is_interrupting());

    let answered = ask(&mut app, "abort", "", None, Vec::new());

    assert_eq!(answered["interrupted"], true);
    assert!(app.is_interrupting());
}

#[test]
fn an_abort_question_with_nothing_running_interrupts_nothing() {
    let mut app = app();
    assert!(!app.is_interrupting());

    let answered = ask(&mut app, "abort", "", None, Vec::new());

    assert_eq!(answered["interrupted"], false);
    assert!(!app.is_interrupting());
}

#[test]
fn setting_the_title_is_taken_once_and_only_once() {
    let mut app = app();
    ask(&mut app, "set_title", "a new title", None, Vec::new());
    assert_eq!(app.take_title_change().as_deref(), Some("a new title"));
    assert_eq!(app.take_title_change(), None);
}

#[test]
fn a_header_can_be_set_and_restored() {
    let mut app = app();
    assert!(app.header_override().is_none());
    ask(&mut app, "set_header", "", None, vec!["custom header"]);
    assert_eq!(
        app.header_override(),
        Some(["custom header".to_string()].as_slice())
    );
    ask(&mut app, "set_header", "", None, Vec::new());
    assert!(app.header_override().is_none());
}

/// An extension's header takes the first screen's place at the top of the scrollback, even
/// in a session that opens quietly, and gives it back once withdrawn.
#[test]
fn a_set_header_opens_the_scrollback_in_the_first_screens_place() {
    let mut options = TuiOptions::default();
    options.settings.quiet_startup = micro_config::QuietStartup::On;
    let mut app = App::new(&[], options);
    app.transcript.push_user("a prompt");
    assert!(!app.plain_lines().iter().any(|row| row.contains("█")));

    ask(&mut app, "set_header", "", None, vec!["custom header"]);
    let rows = app.plain_lines();
    assert_eq!(rows[0].trim(), "custom header", "{rows:#?}");
    assert!(rows.iter().any(|row| row.contains("a prompt")));

    ask(&mut app, "set_header", "", None, Vec::new());
    let rows = app.plain_lines();
    assert!(!rows.iter().any(|row| row.contains("custom header")));
    let first = rows.iter().find(|row| !row.is_empty());
    assert!(
        first.is_some_and(|row| row.contains("a prompt")),
        "{rows:#?}"
    );
}

/// A response from a model other than the selected one is what a virtual model routed to,
/// and is shown until the selection changes.
#[test]
fn the_model_a_virtual_model_routed_to_is_remembered() {
    let answered = |provider: &str, model: &str| AgentEvent::MessageEnd {
        message: micro_types::Message::Assistant(micro_types::AssistantMessage {
            charged: None,
            content: Vec::new(),
            provider: provider.into(),
            model: model.into(),
            usage: Default::default(),
            stop_reason: micro_types::StopReason::Stop,
            error: None,
            timestamp: 0,
        }),
    };
    let mut app = app();
    app.set_model_label("router/auto".into());
    app.apply_event(answered("anthropic", "claude-sonnet-5"));
    assert_eq!(app.routed_model(), Some("anthropic/claude-sonnet-5"));

    app.set_model_label("anthropic/claude-sonnet-5".into());
    assert_eq!(app.routed_model(), None);
    app.apply_event(answered("anthropic", "claude-sonnet-5"));
    assert_eq!(
        app.routed_model(),
        None,
        "the selected model answering is not a route"
    );
}

#[test]
fn a_footer_can_be_set_and_restored() {
    let mut app = app();
    assert!(app.footer_override().is_none());
    ask(&mut app, "set_footer", "", None, vec!["custom footer"]);
    assert_eq!(
        app.footer_override(),
        Some(["custom footer".to_string()].as_slice())
    );
    ask(&mut app, "set_footer", "", None, Vec::new());
    assert!(app.footer_override().is_none());
}

/// Once a component has registered for a slot, a `component_changed` push naming its id updates
/// whichever slot that was.
#[test]
fn a_component_changed_push_reaches_the_slot_it_registered_for() {
    let mut app = app();

    ask(
        &mut app,
        "register_component_slot",
        "c-header",
        Some("header"),
        Vec::new(),
    );
    ask(
        &mut app,
        "component_changed",
        "c-header",
        None,
        vec!["fresh header"],
    );
    assert_eq!(
        app.header_override(),
        Some(["fresh header".to_string()].as_slice())
    );

    ask(
        &mut app,
        "register_component_slot",
        "c-footer",
        Some("footer"),
        Vec::new(),
    );
    ask(
        &mut app,
        "component_changed",
        "c-footer",
        None,
        vec!["fresh footer"],
    );
    assert_eq!(
        app.footer_override(),
        Some(["fresh footer".to_string()].as_slice())
    );

    ask(
        &mut app,
        "set_widget",
        "status",
        Some("aboveEditor"),
        vec!["first"],
    );
    ask(
        &mut app,
        "register_component_slot",
        "c-widget",
        Some("widget:status"),
        Vec::new(),
    );
    ask(
        &mut app,
        "component_changed",
        "c-widget",
        None,
        vec!["second"],
    );
    assert_eq!(app.widgets_above(), vec![vec!["second".to_string()]]);

    let answer = ask(
        &mut app,
        "component_changed",
        "nobody-registered-this",
        None,
        vec!["x"],
    );
    assert_eq!(answer, serde_json::json!({}));
}

/// Registering a new id for a slot retires whichever id was there before.
#[test]
fn registering_a_slot_again_retires_the_previous_id() {
    let mut app = app();
    ask(
        &mut app,
        "register_component_slot",
        "c-old",
        Some("header"),
        Vec::new(),
    );
    ask(
        &mut app,
        "register_component_slot",
        "c-new",
        Some("header"),
        Vec::new(),
    );

    ask(&mut app, "component_changed", "c-old", None, vec!["stale"]);
    assert!(
        app.header_override().is_none(),
        "the old id no longer reaches the header"
    );

    ask(
        &mut app,
        "component_changed",
        "c-new",
        None,
        vec!["current"],
    );
    assert_eq!(
        app.header_override(),
        Some(["current".to_string()].as_slice())
    );
}

#[test]
fn a_working_message_overrides_the_turns_own_label() {
    let mut app = app();
    app.busy("thinking");
    assert_eq!(app.activity(), "thinking");
    ask(
        &mut app,
        "set_working_message",
        "",
        Some("cooking up an answer"),
        Vec::new(),
    );
    assert_eq!(app.activity(), "cooking up an answer");

    ask(&mut app, "set_working_message", "", None, Vec::new());
    assert_eq!(app.activity(), "thinking");
}

#[test]
fn working_visible_hides_and_restores_the_activity_line() {
    let mut app = app();
    assert!(app.working_visible());
    ask(&mut app, "set_working_visible", "false", None, Vec::new());
    assert!(!app.working_visible());
    ask(&mut app, "set_working_visible", "true", None, Vec::new());
    assert!(app.working_visible());
}

#[test]
fn a_working_indicator_can_be_set_hidden_and_reset() {
    let mut app = app();

    assert_eq!(
        app.indicator_frame(),
        crate::render::status::spinner_frame(0)
    );

    ask(
        &mut app,
        "set_working_indicator",
        "set",
        Some("1000"),
        vec!["*"],
    );
    assert_eq!(app.indicator_frame(), "*");

    ask(&mut app, "set_working_indicator", "set", None, Vec::new());
    assert_eq!(app.indicator_frame(), "");

    ask(&mut app, "set_working_indicator", "reset", None, Vec::new());
    assert_eq!(
        app.indicator_frame(),
        crate::render::status::spinner_frame(0)
    );
}

#[test]
fn a_hidden_thinking_label_can_be_set_and_reset() {
    let mut app = app();
    assert_eq!(app.hidden_thinking_label(), "Thinking...");
    ask(
        &mut app,
        "set_hidden_thinking_label",
        "",
        Some("Reasoning"),
        Vec::new(),
    );
    assert_eq!(app.hidden_thinking_label(), "Reasoning");
    ask(&mut app, "set_hidden_thinking_label", "", None, Vec::new());
    assert_eq!(app.hidden_thinking_label(), "Thinking...");
}

#[test]
fn a_widget_is_set_placed_and_taken_out_by_an_empty_set() {
    let mut app = app();
    assert!(app.widgets_above().is_empty());

    ask(
        &mut app,
        "set_widget",
        "status",
        Some("aboveEditor"),
        vec!["line one", "line two"],
    );
    assert_eq!(
        app.widgets_above(),
        vec![vec!["line one".to_string(), "line two".to_string()]]
    );
    assert!(app.widgets_below().is_empty());

    ask(
        &mut app,
        "set_widget",
        "status",
        Some("aboveEditor"),
        Vec::new(),
    );
    assert!(app.widgets_above().is_empty());
}

#[test]
fn a_widget_placed_below_the_editor_does_not_appear_above_it() {
    let mut app = app();
    ask(
        &mut app,
        "set_widget",
        "footer-note",
        Some("belowEditor"),
        vec!["hello"],
    );
    assert!(app.widgets_above().is_empty());
    assert_eq!(app.widgets_below(), vec![vec!["hello".to_string()]]);
}

#[test]
fn a_long_widget_is_cut_off_with_a_note() {
    let mut app = app();
    let lines: Vec<&str> = (0..15).map(|_| "x").collect();
    ask(&mut app, "set_widget", "long", Some("aboveEditor"), lines);
    let shown = &app.widgets_above()[0];
    assert_eq!(shown.len(), MAX_WIDGET_LINES + 1);
    assert_eq!(shown.last().unwrap(), "... (widget truncated)");
}

fn only_tool(app: &App) -> &crate::transcript::ToolEntry {
    match app.transcript.entries().get(1) {
        Some(crate::transcript::Entry::Tool(tool)) => tool,
        other => panic!("expected a tool entry, got {other:?}"),
    }
}

/// A tool's renderCall answer lands on the call it was asked about, by id, and is read straight
/// off the entry.
#[test]
fn a_tools_rendercall_answer_is_stored_on_its_entry() {
    let mut app = app();
    app.apply_event(micro_types::AgentEvent::ToolStart {
        id: "call_1".into(),
        name: "weather".into(),
        arguments: serde_json::json!({}),
    });

    ask(
        &mut app,
        "tool_call_rendered",
        "call_1",
        Some("component-0"),
        vec!["lima: sunny"],
    );

    let tool = only_tool(&app);
    assert_eq!(tool.call_component_id.as_deref(), Some("component-0"));
    assert_eq!(tool.call_lines, Some(vec!["lima: sunny".to_string()]));
    assert!(tool.has_custom_render());
}

#[test]
fn a_tools_renderresult_answer_joins_its_rendercall_answer() {
    let mut app = app();
    app.apply_event(micro_types::AgentEvent::ToolStart {
        id: "call_1".into(),
        name: "weather".into(),
        arguments: serde_json::json!({}),
    });
    ask(
        &mut app,
        "tool_call_rendered",
        "call_1",
        Some("component-0"),
        vec!["lima:"],
    );
    ask(
        &mut app,
        "tool_result_rendered",
        "call_1",
        Some("component-1"),
        vec!["sunny, 18°C"],
    );

    let tool = only_tool(&app);
    assert_eq!(tool.render_lines(), vec!["lima:", "sunny, 18°C"]);
}

/// A component pushing its own change.
#[test]
fn a_pushed_component_change_updates_whichever_renderer_registered_it() {
    let mut app = app();
    app.apply_event(micro_types::AgentEvent::ToolStart {
        id: "call_1".into(),
        name: "weather".into(),
        arguments: serde_json::json!({}),
    });
    ask(
        &mut app,
        "tool_call_rendered",
        "call_1",
        Some("component-0"),
        vec!["checking..."],
    );

    ask(
        &mut app,
        "component_changed",
        "component-0",
        None,
        vec!["lima: sunny"],
    );

    let tool = only_tool(&app);
    assert_eq!(tool.call_lines, Some(vec!["lima: sunny".to_string()]));
}

#[test]
fn editor_text_can_be_set_and_a_paste_goes_through_the_editors_own_handling() {
    let mut app = app();
    ask(&mut app, "set_editor_text", "", Some("hello"), Vec::new());
    assert_eq!(app.editor.text(), "hello");

    let large = "x".repeat(5000);
    ask(&mut app, "paste_to_editor", "", Some(&large), Vec::new());
    assert!(app.editor.text().contains("hello"));
    assert_ne!(app.editor.expanded_text().len(), app.editor.text().len());
}

#[test]
fn tools_expanded_folds_and_unfolds_every_entry() {
    let mut app = app();
    app.transcript.apply(&AgentEvent::ToolStart {
        id: "call_1".into(),
        name: "read".into(),
        arguments: serde_json::json!({ "path": "a.rs" }),
    });
    assert!(app.transcript.any_collapsed());
    ask(&mut app, "set_tools_expanded", "true", None, Vec::new());
    assert!(!app.transcript.any_collapsed());
    ask(&mut app, "set_tools_expanded", "false", None, Vec::new());
    assert!(app.transcript.any_collapsed());
}

#[test]
fn watching_terminal_input_toggles_on_and_off() {
    let mut app = app();
    assert!(!app.wants_terminal_input());
    ask(&mut app, "watch_terminal_input", "", None, Vec::new());
    assert!(app.wants_terminal_input());
    ask(&mut app, "unwatch_terminal_input", "", None, Vec::new());
    assert!(!app.wants_terminal_input());
}

#[test]
fn a_theme_named_by_a_reader_is_switched_to() {
    let mut app = app();
    app.set_theme(Theme::light());
    let answer = ask(&mut app, "set_theme", "dark", None, Vec::new());
    assert_eq!(answer["ok"], true);
    assert_eq!(app.theme.name, "dark");
}

#[test]
fn a_theme_that_does_not_exist_is_answered_rather_than_applied() {
    let mut app = app();
    let before = app.theme;
    let answer = ask(&mut app, "set_theme", "nocturne", None, Vec::new());
    assert_eq!(answer["ok"], false);
    assert_eq!(app.theme, before);
}

/// The shape `getTheme` hands an extension back.
#[test]
fn a_theme_snapshot_can_be_set_back() {
    let mut options = TuiOptions::default();
    options.settings.terminal.true_color = micro_config::Capability::On;
    let mut app = App::new(&[], options);
    let mut colors = serde_json::Map::new();
    for token in Theme::TOKEN_NAMES {
        colors.insert((*token).to_string(), serde_json::json!("#123456"));
    }
    let answer = ask(
        &mut app,
        "set_theme",
        "custom",
        Some(&serde_json::Value::Object(colors).to_string()),
        Vec::new(),
    );
    assert_eq!(answer["ok"], true);
    assert_eq!(
        app.theme.accent,
        ratatui::style::Color::Rgb(0x12, 0x34, 0x56)
    );
}

#[test]
fn a_terminal_forced_to_its_palette_gets_every_theme_reduced() {
    let mut options = TuiOptions::default();
    options.settings.terminal.true_color = micro_config::Capability::Off;
    let mut app = App::new(&[], options);
    assert!(!matches!(app.theme.accent, Color::Rgb(..)));

    app.set_theme(Theme::light());
    assert!(!matches!(app.theme.accent, Color::Rgb(..)));
}

#[test]
fn a_custom_overlay_opens_with_its_first_lines_and_takes_the_keyboard() {
    let mut app = app();
    assert!(app.component_overlay_id().is_none());
    assert!(!app.overlay_is_open());

    let (request, _answered) = crate::ui::UiRequest::for_test(
        "custom",
        "component-1",
        None,
        vec!["hello from the component".to_string()],
    );
    app.ask_question(request);
    assert_eq!(app.component_overlay_id(), Some("component-1"));
    assert_eq!(
        app.component_overlay_lines(),
        Some(["hello from the component".to_string()].as_slice())
    );
    assert!(app.overlay_is_open());
}

#[test]
fn a_component_cursor_marker_is_kept_for_rendering_but_not_shown() {
    let mut app = app();
    let (request, _answered) = crate::ui::UiRequest::for_test(
        "custom",
        "component-1",
        None,
        vec![format!("hello{CURSOR_MARKER} world")],
    );
    app.ask_question(request);

    assert_eq!(
        app.component_overlay_lines(),
        Some(["hello world".to_string()].as_slice())
    );
    assert_eq!(app.component_overlay_cursor(), Some((0, 5)));
}

#[test]
fn file_completion_walks_the_workspace_not_its_display_label() {
    let workspace = std::env::temp_dir().join(format!(
        "micro-tui-completion-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    std::fs::create_dir(&workspace).expect("workspace");
    std::fs::write(workspace.join("note.md"), "note").expect("workspace file");

    let options = TuiOptions {
        cwd: workspace.clone(),
        ..Default::default()
    };
    let mut app = App::new(&[], options);
    app.cwd = "~".to_string();
    assert!(app.workspace_files().iter().any(|path| path == "note.md"));

    std::fs::remove_dir_all(workspace).expect("remove workspace");
}

#[test]
fn file_completion_keeps_ignored_documents_available_for_citation() {
    let workspace = std::env::temp_dir().join(format!(
        "micro-tui-document-completion-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    let private = workspace.join("private");
    std::fs::create_dir_all(&private).expect("workspace");
    std::fs::write(workspace.join(".gitignore"), "private/\n").expect("ignore rule");
    std::fs::write(private.join("brief.md"), "brief").expect("document");

    assert!(walk_workspace(&workspace)
        .iter()
        .any(|path| path == "private/brief.md"));

    std::fs::remove_dir_all(workspace).expect("remove workspace");
}

#[test]
fn file_completion_ignores_git_directory() {
    let workspace = std::env::temp_dir().join(format!(
        "micro-tui-git-completion-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    let git_dir = workspace.join(".git");
    std::fs::create_dir_all(&git_dir).expect("workspace git dir");
    std::fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").expect("git file");
    std::fs::write(workspace.join("main.rs"), "fn main() {}\n").expect("source file");

    let files = walk_workspace(&workspace);
    assert!(files.iter().any(|path| path == "main.rs"));
    assert!(!files.iter().any(|path| path.starts_with(".git")));

    std::fs::remove_dir_all(workspace).expect("remove workspace");
}

/// Escape backs out of the overlay itself, the same as it does for a picker.
#[test]
fn escape_closes_a_custom_overlay_and_cancels_the_question() {
    let mut app = app();
    let (request, mut answered) =
        crate::ui::UiRequest::for_test("custom", "component-1", None, vec!["hi".to_string()]);
    app.ask_question(request);
    assert!(app.component_overlay_id().is_some());

    assert_eq!(app.handle(Action::Cancel), Outcome::Handled);
    assert!(app.component_overlay_id().is_none());
    assert_eq!(
        answered.try_recv().expect("cancelled at once")["cancelled"],
        true
    );
}

/// The component finishing on its own.
#[test]
fn a_component_finishing_itself_closes_the_overlay_with_its_result() {
    let mut app = app();
    let (request, mut answered) =
        crate::ui::UiRequest::for_test("custom", "component-1", None, vec!["hi".to_string()]);
    app.ask_question(request);

    ask(
        &mut app,
        "custom_done",
        "",
        Some(r#"{"picked": "yes"}"#),
        Vec::new(),
    );
    assert!(app.component_overlay_id().is_none());
    assert_eq!(answered.try_recv().unwrap()["value"]["picked"], "yes");
}

#[test]
fn a_key_pushed_answer_redraws_the_open_overlay_and_ignores_a_stale_one() {
    let mut app = app();
    let (request, _answered) =
        crate::ui::UiRequest::for_test("custom", "component-1", None, vec!["v0".to_string()]);
    app.ask_question(request);
    app.set_component_overlay_lines("component-1", vec!["v1".to_string()]);
    assert_eq!(
        app.component_overlay_lines(),
        Some(["v1".to_string()].as_slice())
    );

    app.set_component_overlay_lines("some-other-component", vec!["stale".to_string()]);
    assert_eq!(
        app.component_overlay_lines(),
        Some(["v1".to_string()].as_slice())
    );
}

#[test]
fn an_editor_component_can_be_set_and_restored() {
    let mut app = app();
    assert!(app.editor_component_id().is_none());

    ask(
        &mut app,
        "set_editor_component",
        "component-1",
        None,
        vec!["> "],
    );
    assert_eq!(app.editor_component_id(), Some("component-1"));
    assert_eq!(app.editor_component_lines(), ["> ".to_string()]);

    ask(&mut app, "set_editor_component", "", None, Vec::new());
    assert!(app.editor_component_id().is_none());
    assert!(app.editor_component_lines().is_empty());
}

#[test]
fn a_pushed_answer_redraws_the_editor_component_and_ignores_a_stale_one() {
    let mut app = app();
    ask(
        &mut app,
        "set_editor_component",
        "component-1",
        None,
        vec!["v0"],
    );
    app.set_editor_component_lines("component-1", vec!["v1".to_string()]);
    assert_eq!(app.editor_component_lines(), ["v1".to_string()]);

    app.set_editor_component_lines("some-other-component", vec!["stale".to_string()]);
    assert_eq!(app.editor_component_lines(), ["v1".to_string()]);
}

#[test]
fn mouse_drag_selects_and_copies_on_release() {
    let mut app = app();
    app.handle(Action::SelectStart { col: 2, row: 1 });
    assert!(app.selection().is_some());
    assert_eq!(app.selection().unwrap().origin, (2, 1));
    assert!(app.selection().unwrap().dragging);

    app.handle(Action::SelectDrag { col: 10, row: 1 });
    assert_eq!(app.selection().unwrap().current, (10, 1));

    app.handle(Action::SelectEnd { col: 12, row: 1 });
    let sel = app.selection().unwrap();
    assert_eq!(sel.current, (12, 1));
    assert!(!sel.dragging);
    assert_eq!(
        sel.copy_pending,
        Some(crate::render::selection::CopyRequest::Released)
    );

    // Escape clears selection
    app.handle(Action::Cancel);
    assert!(app.selection().is_none());
}

#[test]
fn a_selection_waits_for_the_copy_key_when_it_does_not_copy_itself() {
    let mut options = TuiOptions::default();
    options.settings.copy_on_select = false;
    let mut app = App::new(&[], options);
    app.handle(Action::SelectStart { col: 2, row: 1 });
    app.handle(Action::SelectDrag { col: 9, row: 1 });
    app.handle(Action::SelectEnd { col: 9, row: 1 });
    assert_eq!(app.selection().unwrap().copy_pending, None);

    app.handle(Action::CopyMessage);
    assert_eq!(
        app.selection().unwrap().copy_pending,
        Some(crate::render::selection::CopyRequest::Asked)
    );
}

#[test]
fn the_copy_key_without_a_selection_copies_the_last_answer() {
    let mut app = app();
    app.handle(Action::CopyMessage);
    assert!(app.selection().is_none());
    assert!(rendered_notices(&app)
        .iter()
        .any(|notice| notice.contains("No agent messages to copy")));
}

#[test]
fn a_second_and_third_click_select_a_word_then_a_paragraph() {
    use crate::render::selection::Granularity;

    let mut app = app();
    let click = |app: &mut App| {
        app.handle(Action::SelectStart { col: 4, row: 2 });
        app.handle(Action::SelectEnd { col: 4, row: 2 });
        app.selection().map(|selection| selection.granularity)
    };
    assert_eq!(click(&mut app), None, "one click selects nothing");
    assert_eq!(click(&mut app), Some(Granularity::Word));
    assert_eq!(click(&mut app), Some(Granularity::Paragraph));

    app.handle(Action::SelectStart { col: 9, row: 2 });
    assert_eq!(
        app.selection().map(|selection| selection.granularity),
        Some(Granularity::Character),
        "a click somewhere else starts over"
    );
}

fn scrolled_fullscreen_app(half_pages: bool) -> App {
    let mut options = TuiOptions::default();
    options.settings.half_page_scroll = half_pages;
    let mut app = App::new(&[], options);
    app.set_tui_mode(crate::TuiMode::Fullscreen);
    for index in 0..40 {
        app.transcript.push_user(format!("prompt {index}"));
    }
    app.set_frame(60, 24);
    app.refresh_lines();
    app.set_viewport(20);
    app
}

#[test]
fn end_jumps_back_to_the_latest_message_only_when_scrolled_up() {
    let mut app = scrolled_fullscreen_app(false);
    type_text(&mut app, "draft");
    app.handle(Action::MoveLineStart);

    app.handle(Action::JumpToLatest);
    assert_eq!(
        app.editor.cursor(),
        (0, 5),
        "at the bottom it is the line end"
    );

    app.handle(Action::MoveLineStart);
    app.handle(Action::PageUp);
    assert!(app.is_scrolled_up());
    app.handle(Action::JumpToLatest);
    assert_eq!(app.scroll(), 0);
    assert!(!app.is_scrolled_up());
    assert_eq!(app.editor.cursor(), (0, 0), "the cursor stays put");
}

#[test]
fn a_click_on_the_jump_label_returns_to_the_latest_message() {
    let mut app = scrolled_fullscreen_app(false);
    app.handle(Action::PageUp);
    app.set_jump_label(Some(ratatui::layout::Rect::new(10, 19, 30, 1)));

    app.handle(Action::SelectStart { col: 12, row: 19 });
    assert_eq!(app.scroll(), 0);
    assert!(app.selection().is_none());
}

#[test]
fn half_page_scrolling_moves_half_the_viewport() {
    let mut full = scrolled_fullscreen_app(false);
    full.handle(Action::PageUp);
    assert_eq!(full.scroll(), 20 - PAGE_OVERLAP);

    let mut half = scrolled_fullscreen_app(true);
    half.handle(Action::PageUp);
    assert_eq!(half.scroll(), 10);
}

#[test]
fn control_f_opens_the_search_only_in_full_screen() {
    let mut inline = app();
    inline.set_tui_mode(crate::TuiMode::Inline);
    type_text(&mut inline, "ab");
    inline.handle(Action::MoveLineStart);
    inline.handle(Action::Find);
    assert!(inline.search().is_none());
    assert_eq!(
        inline.editor.cursor(),
        (0, 1),
        "it moves the cursor instead"
    );

    let mut full = scrolled_fullscreen_app(false);
    full.handle(Action::Find);
    assert!(full.search().is_some());
    full.handle(Action::Find);
    assert!(full.search().is_none(), "the same key closes it");
}

#[test]
fn typing_into_the_search_finds_and_reveals_a_match() {
    let mut app = scrolled_fullscreen_app(false);
    type_text(&mut app, "draft");
    app.handle(Action::Find);
    type_text(&mut app, "prompt 3");
    app.handle(Action::Backspace);
    type_text(&mut app, "3");
    app.refresh_search();

    assert_eq!(app.editor.text(), "draft", "the prompt keeps what it had");
    let search = app.search().expect("open");
    assert_eq!(search.query(), "prompt 3");
    assert!(
        search.matches().len() >= 2,
        "prompt 3 and prompt 30 onwards"
    );

    app.handle(Action::Submit);
    app.refresh_search();
    let shown = app.search().unwrap().selected().unwrap();
    let row = app.search().unwrap().matches()[shown].first_row();
    let top = app.first_visible_row();
    assert!(
        row >= top && row < top + 20,
        "row {row} is in view from {top}"
    );

    app.handle(Action::Cancel);
    assert!(app.search().is_none());
    assert_eq!(app.editor.text(), "draft");
}

#[test]
fn the_page_keys_still_scroll_while_searching() {
    let mut app = scrolled_fullscreen_app(false);
    app.handle(Action::Find);
    app.handle(Action::PageUp);
    assert!(app.scroll() > 0);
    assert!(app.search().is_some());
}

#[test]
fn control_s_in_a_picker_dispatches_the_save_line_of_the_highlighted_item() {
    let mut app = app();
    app.open_picker(micro_commands::Picker::new(
        "Reasoning effort",
        vec![micro_commands::PickerItem::new("off", "", "/thinking off")
            .saving("/thinking --default off")],
    ));
    app.handle(Action::SaveDefault);
    assert!(app.picker().is_none());
    assert_eq!(
        app.take_submission().as_deref(),
        Some("/thinking --default off")
    );
}

fn session(id: &str, workspace: &str) -> micro_session::SessionMeta {
    micro_session::SessionMeta {
        v: 1,
        id: id.to_string(),
        created_at: 1,
        updated_at: 1,
        workspace: std::path::PathBuf::from(workspace),
        model_id: "anthropic/claude-opus-5".to_string(),
        title: format!("about {id}"),
        named: false,
        message_count: 2,
        parent: None,
        org_id: None,
        agent_id: None,
    }
}

fn sessions(current: &str) -> micro_commands::SessionChoices {
    micro_commands::SessionChoices {
        sessions: vec![session(current, "/here"), session("older", "/here")],
        workspace: std::path::PathBuf::from("/here"),
        current: Some(current.to_string()),
    }
}

#[test]
fn choosing_a_prompt_forks_from_it() {
    let mut app = app();
    app.open_fork_selector(vec![
        micro_commands::ForkPoint {
            entry_id: "1".into(),
            text: "first".into(),
        },
        micro_commands::ForkPoint {
            entry_id: "3".into(),
            text: "second".into(),
        },
    ]);
    app.handle(Action::MoveUp);
    app.handle(Action::Submit);
    assert!(app.fork_selector().is_none());
    assert_eq!(app.take_submission().as_deref(), Some("/fork 1"));
}

#[test]
fn choosing_a_session_resumes_it() {
    let mut app = app();
    app.open_session_selector(sessions("open"));
    app.handle(Action::MoveDown);
    app.handle(Action::Submit);
    assert!(app.session_selector().is_none());
    assert_eq!(app.take_submission().as_deref(), Some("/resume older"));
}

/// Deleting asks first, and the selector stays open with the session gone from it.
#[test]
fn control_d_deletes_a_session_once_confirmed() {
    let mut app = app();
    app.open_session_selector(sessions("open"));
    app.handle(Action::MoveDown);
    app.handle(Action::QuitOrDelete);
    assert!(app.take_submission().is_none());
    app.handle(Action::Submit);
    assert_eq!(
        app.take_submission().as_deref(),
        Some("/resume --delete older")
    );
    assert_eq!(app.session_selector().unwrap().rows().len(), 1);
}

#[test]
fn escape_backs_out_of_a_rename_before_closing_the_selector() {
    let mut app = app();
    app.open_session_selector(sessions("open"));
    app.handle(Action::Rename);
    app.handle(Action::Insert("plan".into()));
    app.handle(Action::Cancel);
    assert!(app.session_selector().is_some());
    assert!(app.take_submission().is_none());
    app.handle(Action::Cancel);
    assert!(app.session_selector().is_none());
}

/// A fresh list from the store replaces the one showing, leaving the search typed in place.
#[test]
fn the_open_selector_takes_the_store_as_it_now_is() {
    let mut app = app();
    app.open_session_selector(sessions("open"));
    app.handle(Action::Insert("older".into()));
    app.open_session_selector(micro_commands::SessionChoices {
        sessions: vec![session("open", "/here")],
        ..sessions("open")
    });
    let selector = app.session_selector().unwrap();
    assert_eq!(selector.query(), "older");
    assert!(selector.rows().is_empty());
}

#[test]
fn control_s_does_nothing_in_a_picker_without_defaults() {
    let mut app = app();
    app.open_picker(micro_commands::Picker::new(
        "Sessions",
        vec![micro_commands::PickerItem::new("one", "", "/resume one")],
    ));
    app.handle(Action::SaveDefault);
    assert!(app.picker().is_some());
}

#[test]
fn mouse_click_without_drag_clears_selection() {
    let mut app = app();
    app.handle(Action::SelectStart { col: 5, row: 5 });
    app.handle(Action::SelectEnd { col: 5, row: 5 });
    assert!(app.selection().is_none());
}
