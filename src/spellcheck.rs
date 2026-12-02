//! On-demand access to the registered Windows spelling provider.
//! Each call owns its COM apartment and can run off the UI thread.
use std::ptr;
use windows::{
    core::{Interface, PCWSTR, PWSTR},
    Win32::{
        Globalization::{CORRECTIVE_ACTION_DELETE, CORRECTIVE_ACTION_GET_SUGGESTIONS,
            CORRECTIVE_ACTION_NONE, CORRECTIVE_ACTION_REPLACE, ISpellChecker2, ISpellCheckerFactory, SpellCheckerFactory},
        System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED},
    },
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Correction { None, Suggestions, Replace(String), Delete }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue { pub start: u32, pub length: u32, pub correction: Correction }

struct Apartment;
impl Apartment {
    fn initialize() -> Result<Self, String> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().map_err(|error| format!("Windows spellcheck initialization failed: {error}"))?; }
        Ok(Self)
    }
}
impl Drop for Apartment { fn drop(&mut self) { unsafe { CoUninitialize(); } } }

struct OwnedString(PWSTR);
impl Drop for OwnedString { fn drop(&mut self) { unsafe { if !self.0.is_null() { CoTaskMemFree(Some(self.0.0.cast())); } } } }
impl OwnedString {
    fn read(&self) -> Result<String, String> {
        if self.0.is_null() { return Err("The Windows spelling provider returned an empty string pointer.".into()); }
        unsafe { self.0.to_string().map_err(|error| format!("The spelling provider returned invalid Unicode: {error}")) }
    }
}

fn wide(text: &str) -> Result<Vec<u16>, String> {
    if text.contains('\0') { return Err("The text contains a NUL character and cannot be spellchecked.".into()); }
    Ok(text.encode_utf16().chain(Some(0)).collect())
}

pub fn check(language: &str, text: &str) -> Result<Vec<Issue>, String> {
    check_with_ignored(language, text, &[])
}

/// Ignore words for this check using the Windows provider's own matching rules.
/// The ignored words are not added to the user's persistent dictionary.
pub fn check_with_ignored(language: &str, text: &str, ignored: &[String]) -> Result<Vec<Issue>, String> {
    let language = wide(language)?;
    let text = wide(text)?;
    let ignored = ignored.iter().map(|word| wide(word)).collect::<Result<Vec<_>, _>>()?;
    let _apartment = Apartment::initialize()?;
    unsafe {
        let factory: ISpellCheckerFactory = CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER)
            .map_err(|error| format!("The Windows spelling provider could not be started: {error}"))?;
        if !factory.IsSupported(PCWSTR(language.as_ptr())).map_err(|error| error.to_string())?.as_bool() {
            return Err("Windows has no spelling provider for the selected language.".into());
        }
        let checker = factory.CreateSpellChecker(PCWSTR(language.as_ptr())).map_err(|error| error.to_string())?;
        for word in &ignored {
            checker.Ignore(PCWSTR(word.as_ptr())).map_err(|error| format!("Windows could not ignore the selected word: {error}"))?;
        }
        // ISpellChecker::Check rejects an empty string, although there can be
        // no spelling errors in it. Still validate the language and ignored
        // words above, so empty documents follow the same provider contract.
        if text.len() == 1 { return Ok(Vec::new()); }
        let errors = checker.Check(PCWSTR(text.as_ptr())).map_err(|error| error.to_string())?;
        let mut result = Vec::new();
        loop {
            let mut item = None;
            errors.Next(&mut item).ok().map_err(|error| error.to_string())?;
            let Some(item) = item else { break; };
            let start = item.StartIndex().map_err(|error| error.to_string())?;
            let length = item.Length().map_err(|error| error.to_string())?;
            let end = start.checked_add(length).ok_or("The spelling provider returned an invalid range.")?;
            if length == 0 || end as usize >= text.len() || String::from_utf16(&text[start as usize..end as usize]).is_err() {
                return Err("The spelling provider returned an invalid range.".into());
            }
            let action = item.CorrectiveAction().map_err(|error| error.to_string())?;
            let correction = if action == CORRECTIVE_ACTION_NONE { Correction::None }
                else if action == CORRECTIVE_ACTION_GET_SUGGESTIONS { Correction::Suggestions }
                else if action == CORRECTIVE_ACTION_REPLACE { Correction::Replace(OwnedString(item.Replacement().map_err(|error| error.to_string())?).read()?) }
                else if action == CORRECTIVE_ACTION_DELETE { Correction::Delete }
                else { return Err("The spelling provider returned an unknown correction action.".into()); };
            result.push(Issue { start, length, correction });
        }
        Ok(result)
    }
}

pub fn suggestions(language: &str, word: &str) -> Result<Vec<String>, String> {
    let language = wide(language)?;
    let word = wide(word)?;
    let _apartment = Apartment::initialize()?;
    unsafe {
        let factory: ISpellCheckerFactory = CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER)
            .map_err(|error| format!("The Windows spelling provider could not be started: {error}"))?;
        let checker = factory.CreateSpellChecker(PCWSTR(language.as_ptr())).map_err(|error| error.to_string())?;
        let values = checker.Suggest(PCWSTR(word.as_ptr())).map_err(|error| error.to_string())?;
        let mut result = Vec::new();
        loop {
            let mut value = [PWSTR(ptr::null_mut())];
            let mut fetched = 0;
            values.Next(&mut value, Some(&mut fetched)).ok().map_err(|error| error.to_string())?;
            if fetched == 0 { break; }
            result.push(OwnedString(value[0]).read()?);
        }
        Ok(result)
    }
}

/// Add a user-selected word to the Windows spelling provider's dictionary.
pub fn add_to_dictionary(language: &str, word: &str) -> Result<(), String> {
    if word.is_empty() { return Err("There is no word to add to the dictionary.".into()); }
    let language = wide(language)?;
    let word = wide(word)?;
    let _apartment = Apartment::initialize()?;
    unsafe {
        let factory: ISpellCheckerFactory = CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER)
            .map_err(|error| format!("The Windows spelling provider could not be started: {error}"))?;
        if !factory.IsSupported(PCWSTR(language.as_ptr())).map_err(|error| error.to_string())?.as_bool() {
            return Err("Windows has no spelling provider for the selected language.".into());
        }
        let checker = factory.CreateSpellChecker(PCWSTR(language.as_ptr())).map_err(|error| error.to_string())?;
        checker.Add(PCWSTR(word.as_ptr())).map_err(|error| format!("Windows could not add the word to the dictionary: {error}"))
    }
}

/// Remove a user-selected word from the Windows spelling provider's dictionary.
pub fn remove_from_dictionary(language: &str, word: &str) -> Result<(), String> {
    if word.is_empty() { return Err("There is no word to remove from the dictionary.".into()); }
    let language = wide(language)?;
    let word = wide(word)?;
    let _apartment = Apartment::initialize()?;
    unsafe {
        let factory: ISpellCheckerFactory = CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER)
            .map_err(|error| format!("The Windows spelling provider could not be started: {error}"))?;
        if !factory.IsSupported(PCWSTR(language.as_ptr())).map_err(|error| error.to_string())?.as_bool() {
            return Err("Windows has no spelling provider for the selected language.".into());
        }
        let checker = factory.CreateSpellChecker(PCWSTR(language.as_ptr())).map_err(|error| error.to_string())?;
        let checker: ISpellChecker2 = checker.cast().map_err(|error| format!("This Windows spelling provider cannot remove dictionary words: {error}"))?;
        checker.Remove(PCWSTR(word.as_ptr())).map_err(|error| format!("Windows could not remove the word from the dictionary: {error}"))
    }
}
