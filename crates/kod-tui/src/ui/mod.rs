//! UI rendering components.

pub mod activity_badge;
pub mod activity_rail;
pub mod agent_panel;
pub mod approval;
pub mod chat;
pub mod chat_fingerprint;
pub mod completions;
pub mod header;
pub mod help;
pub mod input;
pub mod palette;
pub mod question;
pub mod status;

pub use agent_panel::AgentPanelWidget;
pub use approval::ApprovalWidget;
pub use chat::ChatWidget;
pub use completions::CompletionsWidget;
pub use header::HeaderWidget;
pub use help::HelpWidget;
pub use input::InputWidget;
pub use palette::PaletteWidget;
pub use question::QuestionWidget;
pub use status::StatusWidget;
