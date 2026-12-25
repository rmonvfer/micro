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
            command_menu: vec![crate::menu::MenuItem {
                value: "review-changes".to_string(),
                description: "skill — Review the current changes.".to_string(),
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

/// Build a request the way the runtime's arrives, hand it to `ask_question`, and read back whatever
/// it answered.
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

/// A command that needs more access is put to the user, and what they pick is the answer.
#[test]
fn an_access_question_is_answered_with_the_choice_picked() {
    let mut app = app();
    let (request, mut answered) = crate::ui::UiRequest::for_test(
        "sandbox_access",
        "Allow the network?",
        None,
        vec!["Allow once".to_string(), "Deny".to_string()],
    );
    app.ask_question(request);
    assert!(app.overlay_is_open());
    assert!(answered.try_recv().is_err(), "nothing is answered yet");

    app.handle(Action::MoveDown);
    app.handle(Action::Submit);

    assert!(!app.overlay_is_open());
    assert_eq!(answered.try_recv().unwrap()["value"], "Deny");
}

/// A request the interface has no way to show is cancelled, so nothing waits on it.
#[test]
fn a_request_that_cannot_be_shown_is_cancelled() {
    let mut app = app();
    let answer = ask(&mut app, "unheard_of", "", None, Vec::new());
    assert_eq!(answer["cancelled"], true);
    assert!(!app.overlay_is_open());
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
