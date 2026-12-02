//! Windows locale formatting shared by date insertion and log files.
use std::ptr;
use windows_sys::Win32::{
    Globalization::{GetDateFormatEx, GetTimeFormatEx, DATE_SHORTDATE, TIME_NOSECONDS},
    System::SystemInformation::GetLocalTime,
};

pub fn local_datetime() -> Result<String, &'static str> {
    let (time, date) = local_time_and_date()?;
    Ok(format!("{time} {date}"))
}

pub fn local_time_and_date() -> Result<(String, String), &'static str> {
    unsafe {
        let mut now = std::mem::zeroed();
        GetLocalTime(&mut now);
        let time_len = GetTimeFormatEx(ptr::null(), TIME_NOSECONDS, &now, ptr::null(), ptr::null_mut(), 0);
        let date_len = GetDateFormatEx(ptr::null(), DATE_SHORTDATE, &now, ptr::null(), ptr::null_mut(), 0, ptr::null());
        if time_len <= 0 || date_len <= 0 { return Err("Could not format the local time and date."); }
        let mut time = vec![0u16; time_len as usize];
        let mut date = vec![0u16; date_len as usize];
        if GetTimeFormatEx(ptr::null(), TIME_NOSECONDS, &now, ptr::null(), time.as_mut_ptr(), time_len) != time_len
            || GetDateFormatEx(ptr::null(), DATE_SHORTDATE, &now, ptr::null(), date.as_mut_ptr(), date_len, ptr::null()) != date_len {
            return Err("Could not format the local time and date.");
        }
        Ok((String::from_utf16(&time[..time.len() - 1]).map_err(|_| "Invalid local time")?,
            String::from_utf16(&date[..date.len() - 1]).map_err(|_| "Invalid local date")?))
    }
}
