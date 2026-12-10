//! Read-only support for observed Microsoft Notepad session records.
//! This does not establish compatibility with every version or permit cache writes.
pub mod tab_state;
mod source_file;
pub mod text_file;
pub mod cache;
pub mod window_state;
pub mod companion_state;
pub mod session;
pub mod backup;

pub mod workspace;
pub mod editor;
pub mod import;
pub mod file_save;
pub mod startup;
pub mod legacy;
pub mod theme;
pub mod document_search;
pub mod font;
pub mod history;
pub mod datetime;
pub mod spellcheck;
pub mod spell_context;
pub mod temporary_recovery;
pub mod session_backup;
pub mod session_recovery;
pub mod session_lock;
pub mod print_format;
pub mod markdown;
pub mod markdown_edit;
pub mod line_projection;
#[cfg(windows)]
pub mod scintilla_offsets;
#[cfg(windows)]
pub mod scintilla_compat;
