use kod_tui::app::{AppMode, InputMode};
use kod_tui::event::{Event, KeyCode};
use kod_tui::main_loop::TuiLoop;

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn test_tui_loop_creation() {
    let tui = TuiLoop::new();
    assert!(tui.is_initialized());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn test_tui_event_processing() {
    let mut tui = TuiLoop::new();

    tui.handle_event(Event::Key(KeyCode::Char('i')))
        .await
        .unwrap();
    tui.handle_event(Event::Key(KeyCode::Char('h')))
        .await
        .unwrap();
    tui.handle_event(Event::Key(KeyCode::Char('i')))
        .await
        .unwrap();

    assert_eq!(tui.app().input_mode(), &InputMode::Insert);
    assert_eq!(tui.app().input(), "hi");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn test_tui_input_submission() {
    let mut tui = TuiLoop::new();

    tui.handle_event(Event::Key(KeyCode::Char('i')))
        .await
        .unwrap();
    tui.handle_event(Event::Key(KeyCode::Char('t')))
        .await
        .unwrap();
    tui.handle_event(Event::Key(KeyCode::Char('e')))
        .await
        .unwrap();
    tui.handle_event(Event::Key(KeyCode::Char('s')))
        .await
        .unwrap();
    tui.handle_event(Event::Key(KeyCode::Char('t')))
        .await
        .unwrap();

    tui.handle_event(Event::Key(KeyCode::Enter)).await.unwrap();

    assert_eq!(tui.app().messages().len(), 1);
    assert!(tui.app().messages()[0].content.contains("test"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn test_tui_quit() {
    let mut tui = TuiLoop::new();

    // Esc no longer quits unconditionally — only 'q' does (or Esc while generating/help)
    tui.handle_event(Event::Key(KeyCode::Char('q')))
        .await
        .unwrap();

    assert!(tui.app().should_quit());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn test_escape_does_not_quit_in_normal() {
    let mut tui = TuiLoop::new();
    tui.handle_event(Event::Key(KeyCode::Escape)).await.unwrap();
    assert!(!tui.app().should_quit(), "Esc in normal mode must not quit");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn test_tui_mode_switching() {
    let mut tui = TuiLoop::new();

    assert_eq!(tui.app().mode(), &AppMode::Normal);

    tui.handle_event(Event::Key(KeyCode::Tab)).await.unwrap();
    assert_eq!(tui.app().mode(), &AppMode::AgentPanel);

    tui.handle_event(Event::Key(KeyCode::Tab)).await.unwrap();
    assert_eq!(tui.app().mode(), &AppMode::Normal);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn test_slash_help_opens_the_overlay() {
    let mut tui = TuiLoop::new();

    assert!(!tui.app().show_help(), "overlay starts closed");
    tui.handle_event(Event::UserInput("/help".to_string()))
        .await
        .unwrap();

    // The overlay widget advertises `/help` as an entry point (it
    // renders `? this help (also /help, F1)`); the command must open
    // it. It used to push `SLASH_HELP` as a system message, leaving
    // the overlay reachable only from `?` and F1.
    assert!(
        tui.app().show_help(),
        "`/help` must open the overlay, not push text"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn test_slash_clear_empties_history() {
    let mut tui = TuiLoop::new();

    tui.handle_event(Event::UserInput("hello".to_string()))
        .await
        .unwrap();
    assert_eq!(tui.app().messages().len(), 1);

    // /clear is now queued for confirmation, so confirm with y.
    tui.handle_event(Event::UserInput("/clear".to_string()))
        .await
        .unwrap();
    assert!(!tui.app().messages().is_empty(), "/clear should ask first");
    tui.handle_event(Event::Key(KeyCode::Char('y')))
        .await
        .unwrap();
    assert!(tui.app().messages().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn test_slash_unknown_reports_error() {
    let mut tui = TuiLoop::new();

    tui.handle_event(Event::UserInput("/nope".to_string()))
        .await
        .unwrap();

    assert!(tui.app().messages()[1].content.contains("Unknown command"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn test_response_complete_lands_as_message() {
    let mut tui = TuiLoop::new();
    tui.app_mut().begin_generation();

    tui.handle_event(Event::ResponseChunk("hi ".to_string()))
        .await
        .unwrap();
    tui.handle_event(Event::ResponseComplete(String::new()))
        .await
        .unwrap();

    assert!(!tui.app().is_generating());
    assert_eq!(tui.app().messages().len(), 1);
    assert!(tui.app().messages()[0].content.contains("hi"));
}

#[tokio::test]
async fn test_insert_mode_pageup_scrolls_conversation() {
    let mut tui = TuiLoop::new();
    tui.handle_event(Event::Key(KeyCode::Char('i')))
        .await
        .unwrap();
    assert_eq!(tui.app().input_mode(), &InputMode::Insert);
    tui.handle_event(Event::Key(KeyCode::PageUp)).await.unwrap();
    assert!(!tui.app().is_scrolled_to_bottom());
    tui.handle_event(Event::Key(KeyCode::End)).await.unwrap();
    assert!(tui.app().is_scrolled_to_bottom());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn test_slash_skills_lists_or_points_at_dirs() {
    let mut tui = TuiLoop::new();
    tui.handle_event(Event::UserInput("/skills".to_string()))
        .await
        .unwrap();
    let last = tui.app().messages().last().unwrap();
    assert!(last.content.contains("Skills (") || last.content.contains("~/.agents/skills"));
}

#[tokio::test]
async fn test_tool_events_surface_in_chat() {
    let mut tui = TuiLoop::new();
    tui.handle_event(Event::ToolStarted {
        id: String::new(),
        name: "read".to_string(),
    })
    .await
    .unwrap();
    assert_eq!(tui.app().current_tool(), Some(&"read".to_string()));
    tui.handle_event(Event::ToolCompleted {
        id: String::new(),
        header: "read".to_string(),
        summary: "ok".to_string(),
    })
    .await
    .unwrap();
    assert_eq!(tui.app().current_tool(), None);
    // The completed call surfaces as a Tool row; its readable data
    // lives in the activity group behind the message (message content
    // is only the `[activity:...]|...` rev token, not the legacy
    // `[read]` header).
    let last = tui.app().messages().last().unwrap();
    assert_eq!(last.role, kod_types::MessageRole::Tool);
    let group = tui
        .app()
        .activity_group(&last.id)
        .expect("expected an activity group behind the Tool message");
    assert_eq!(group.steps.len(), 1);
    assert_eq!(
        group.steps[0].status,
        kod_tui::app::activity::ActivityStatus::Completed
    );
    assert_eq!(group.steps[0].output, "ok");
    // And the user sees it: expand the rail and the rendered chat
    // shows the step body.
    assert!(tui.app_mut().toggle_newest_activity_group());
    let area = tuvix::geometry::Rect::new(0, 0, 100, 40);
    let mut buf = tuvix::buffer::Buffer::empty(area);
    kod_tui::ui::ChatWidget::new().render(tui.app(), area, &mut buf);
    let text: String = buf.content.iter().map(|c| c.symbol.to_string()).collect();
    assert!(text.contains("ok"), "got: {text}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn test_enter_submits_slash_command() {
    // Regression: with the completion popup open, Enter used to only accept
    // the completion and swallow the submit — slash commands never ran.
    let mut tui = TuiLoop::new();
    tui.handle_event(Event::Key(KeyCode::Char('i')))
        .await
        .unwrap();
    for ch in ['/', 'h', 'e', 'l', 'p'] {
        tui.handle_event(Event::Key(KeyCode::Char(ch)))
            .await
            .unwrap();
    }
    assert!(tui.app().show_completions());
    tui.handle_event(Event::Key(KeyCode::Enter)).await.unwrap();
    // The dispatch reached `/help`, which opens the overlay — that
    // is the observable proof the command ran. The pre-fix count
    // check (`messages().len() >= 2`) no longer applies: the
    // command does not push a message.
    assert!(
        tui.app().show_help(),
        "Enter with the completion popup open must dispatch `/help`"
    );
}
