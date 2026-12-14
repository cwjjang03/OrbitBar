use crate::{decode, wide};
use anyhow::{anyhow, bail, ensure, Context, Result};
use chrono::{DateTime, Datelike, Days, Local, Months, NaiveDate, NaiveDateTime, TimeZone};
use reqwest::{blocking::Client, redirect::Policy, Url};
use roxmltree::{Document, Node};
use std::{
    io::Read,
    ptr,
    time::{Duration, Instant},
};
use windows_sys::Win32::Security::Credentials::*;
use zeroize::Zeroizing;

// Optional build-time alias for an existing Windows Credential Manager entry.
// This is the entry name only. Credentials are provided at runtime by Windows.
const TARGET: &str = match option_env!("ORBITBAR_CALENDAR_ENTRY") {
    Some(name) => name,
    None => "OrbitBar.iCloud.Calendar",
};
#[derive(Clone)]
pub struct Event {
    pub title: String,
    pub calendar: String,
    pub start: DateTime<Local>,
    pub end: DateTime<Local>,
    pub all: bool,
}
impl Event {
    pub fn on(&self, date: NaiveDate) -> bool {
        self.start.date_naive() == date
            || (self.start.date_naive() < date
                && self.end.naive_local() > date.and_hms_opt(0, 0, 0).unwrap())
    }
}
#[derive(Default)]
pub struct Agenda {
    pub events: Vec<Event>,
    pub omitted: usize,
    pub count: usize,
}
pub fn shifted(date: NaiveDate, delta: i32) -> NaiveDate {
    let months = Months::new(delta.unsigned_abs());
    (if delta < 0 {
        date.checked_sub_months(months)
    } else {
        date.checked_add_months(months)
    })
    .filter(|d| (1900..=2199).contains(&d.year()))
    .unwrap_or(date)
}
fn datetime(param: &str, value: &str) -> Option<(DateTime<Local>, bool)> {
    if value.len() == 8 {
        let d = NaiveDate::parse_from_str(value, "%Y%m%d").ok()?;
        return Some((
            Local
                .from_local_datetime(&d.and_hms_opt(0, 0, 0)?)
                .earliest()?,
            true,
        ));
    }
    let t = NaiveDateTime::parse_from_str(value.trim_end_matches('Z'), "%Y%m%dT%H%M%S").ok()?;
    let local = if value.ends_with('Z') {
        t.and_utc().with_timezone(&Local)
    } else if let Some(id) = param.split(';').find_map(|s| s.strip_prefix("TZID=")) {
        id.trim_matches('"')
            .parse::<chrono_tz::Tz>()
            .ok()?
            .from_local_datetime(&t)
            .earliest()?
            .with_timezone(&Local)
    } else {
        Local.from_local_datetime(&t).earliest()?
    };
    Some((local, false))
}
fn duration(value: &str) -> Option<chrono::Duration> {
    let mut n = 0i64;
    let mut total = 0;
    let mut units = false;
    for c in value.strip_prefix('P')?.chars() {
        if let Some(d) = c.to_digit(10) {
            n = n.checked_mul(10)?.checked_add(d as i64)?;
            if n > 315360000 {
                return None;
            }
        } else if c != 'T' {
            total += n * match c {
                'D' => 86400,
                'W' => 604800,
                'H' => 3600,
                'M' => 60,
                'S' => 1,
                _ => return None,
            };
            n = 0;
            units = true
        }
    }
    if !units || n != 0 {
        return None;
    }
    chrono::Duration::try_seconds(total)
}
fn parse_event(s: &str, name: &str) -> Result<Option<Event>> {
    let (mut title, mut start, mut end, mut len) = (String::new(), None, None, None);
    for l in s.lines() {
        if l == "BEGIN:VALARM" {
            break;
        }
        let Some((k, v)) = l.split_once(':') else {
            continue;
        };
        match k.split(';').next().unwrap_or("") {
            "STATUS" if v == "CANCELLED" => return Ok(None),
            "RRULE" | "RDATE" => bail!("반복 일정 미확장"),
            "DTSTART" => start = Some(datetime(k, v).context("시작 시간")?),
            "DTEND" => end = Some(datetime(k, v).context("종료 시간")?),
            "DURATION" => len = Some(duration(v).context("기간")?),
            "SUMMARY" => {
                title = v
                    .replace("\\,", ",")
                    .replace("\\;", ";")
                    .replace("\\n", " ")
                    .replace("\\\\", "\\")
            }
            _ => (),
        }
    }
    let (start, all) = start.context("날짜 없음")?;
    let end = if let Some((e, a)) = end {
        ensure!(a == all);
        e
    } else if let Some(d) = len {
        start.checked_add_signed(d).context("기간")?
    } else if all {
        start + Days::new(1)
    } else {
        start
    };
    ensure!(end > start || (!all && end == start));
    if title.is_empty() {
        title = "제목 없음".into()
    }
    Ok(Some(Event {
        title,
        calendar: name.into(),
        start,
        end,
        all,
    }))
}
fn parse(agenda: &mut Agenda, data: &str, name: &str) -> Result<()> {
    let data = data
        .replace("\r\n", "\n")
        .replace("\n ", "")
        .replace("\n\t", "");
    if !data.contains("BEGIN:VEVENT") {
        agenda.omitted += 1;
    }
    for block in data.split("BEGIN:VEVENT").skip(1) {
        ensure!(
            agenda.events.len() + agenda.omitted < 5000,
            "일정 개수 제한"
        );
        match block
            .split_once("END:VEVENT")
            .context("형식")
            .and_then(|(v, _)| parse_event(v, name))
        {
            Ok(Some(e)) => agenda.events.push(e),
            Ok(None) => (),
            Err(_) => agenda.omitted += 1,
        }
    }
    Ok(())
}
fn vault() -> Result<(String, Zeroizing<String>)> {
    unsafe {
        let mut p = ptr::null_mut();
        ensure!(
            CredReadW(wide(TARGET).as_ptr(), CRED_TYPE_GENERIC, 0, &mut p) != 0,
            "iCloud 계정 연결 필요"
        );
        let c = &*p;
        let res = if !c.CredentialBlob.is_null()
            && !c.UserName.is_null()
            && c.CredentialBlobSize <= 4096
        {
            let mut n = 0;
            while n < 1024 && *c.UserName.add(n) != 0 {
                n += 1
            }
            let user = decode(std::slice::from_raw_parts(c.UserName, n));
            let bytes = std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize);
            let words = Zeroizing::new(
                bytes
                    .chunks_exact(2)
                    .map(|s| u16::from_le_bytes([s[0], s[1]]))
                    .collect::<Vec<_>>(),
            );
            Ok((user, Zeroizing::new(decode(&words))))
        } else {
            Err(anyhow!("iCloud 계정 연결 필요"))
        };
        CredFree(p.cast());
        res
    }
}
fn allowed(url: &Url) -> bool {
    let h = url.host_str().unwrap_or("");
    let shard = h
        .strip_prefix('p')
        .and_then(|s| s.strip_suffix("-caldav.icloud.com"))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    (h == "caldav.icloud.com" || shard)
        && url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
}
fn props<'a, 'b>(n: Node<'a, 'b>) -> impl Iterator<Item = Node<'a, 'b>> {
    n.descendants()
        .filter(|p| {
            p.has_tag_name("propstat")
                && p.children().any(|x| {
                    x.has_tag_name("status")
                        && x.text().and_then(|s| s.split_whitespace().nth(1)) == Some("200")
                })
        })
        .flat_map(|p| {
            p.children()
                .filter(|c| c.has_tag_name("prop"))
                .flat_map(|prop| prop.children())
        })
}
const NS: &str = "xmlns:d='DAV:' xmlns:c='urn:ietf:params:xml:ns:caldav'";
pub fn fetch(day: NaiveDate) -> Result<Agenda> {
    let (user, password) = vault()?;
    read_month(day, user, password)
}
fn read_month(day: NaiveDate, user: String, password: Zeroizing<String>) -> Result<Agenda> {
    let client = Client::builder()
        .redirect(Policy::none())
        .https_only(true)
        .build()
        .map_err(|_| anyhow!("연결 초기화 실패"))?;
    let start = Instant::now();
    let mut bytes = 0;
    let mut request =
        |mut url: Url, depth: u8, body: &str, report: bool| -> Result<(Url, String)> {
            let data = if report {
                body.to_string()
            } else {
                format!("<d:propfind {NS}><d:prop>{body}</d:prop></d:propfind>")
            };
            for _ in 0..5 {
                ensure!(allowed(&url), "허용되지 않은 서버");
                let remain = Duration::from_secs(45)
                    .checked_sub(start.elapsed())
                    .context("시간 초과")?;
                let r = client
                    .request(
                        if report { "REPORT" } else { "PROPFIND" }.parse().unwrap(),
                        url.clone(),
                    )
                    .timeout(remain.min(Duration::from_secs(15)))
                    .header("Depth", depth.to_string())
                    .header("Content-Type", "application/xml; charset=utf-8")
                    .basic_auth(&user, Some(password.as_str()))
                    .body(data.clone())
                    .send()
                    .map_err(|_| anyhow!("iCloud 연결 실패"))?;
                if r.status().is_redirection() {
                    let loc = r
                        .headers()
                        .get("location")
                        .and_then(|s| s.to_str().ok())
                        .context("서버 이동 오류")?;
                    url = url.join(loc)?;
                    continue;
                }
                ensure!(r.status().as_u16() != 401, "iCloud 인증 실패");
                ensure!(
                    r.status().as_u16() == 207,
                    "일정 조회 실패 ({})",
                    r.status().as_u16()
                );
                let mut xml = String::new();
                r.take(8 * 1024 * 1024 + 1)
                    .read_to_string(&mut xml)
                    .map_err(|_| anyhow!("일정 수신 실패"))?;
                bytes += xml.len();
                ensure!(
                    xml.len() <= 8 * 1024 * 1024 && bytes <= 16 * 1024 * 1024,
                    "응답 크기 초과"
                );
                ensure!(
                    Document::parse(&xml)?
                        .root_element()
                        .has_tag_name(("DAV:", "multistatus")),
                    "형식 오류"
                );
                return Ok((url, xml));
            }
            bail!("서버 이동 오류")
        };
    let mut addr = Url::parse("https://caldav.icloud.com/")?;
    for (k, body) in [
        ("current-user-principal", "<d:current-user-principal/>"),
        ("calendar-home-set", "<c:calendar-home-set/>"),
    ] {
        let (url, xml) = request(addr, 0, body, false)?;
        let doc = Document::parse(&xml)?;
        let href = props(doc.root())
            .find(|n| n.has_tag_name(k))
            .and_then(|p| p.children().find(|n| n.has_tag_name("href")))
            .and_then(|x| x.text())
            .context("iCloud 경로 오류")?;
        addr = url.join(href)?;
    }
    let (url, xml) = request(
        addr,
        1,
        "<d:resourcetype/><d:displayname/><c:supported-calendar-component-set/>",
        false,
    )?;
    let doc = Document::parse(&xml)?;
    let mut list = vec![];
    for n in doc.descendants().filter(|x| x.has_tag_name("response")) {
        let ty = props(n)
            .find(|x| x.has_tag_name("resourcetype"))
            .context("캘린더 접근 실패")?;
        if !ty.children().any(|x| x.has_tag_name("calendar")) {
            continue;
        }
        let comps: Vec<_> = props(n)
            .flat_map(|p| p.children())
            .filter(|c| c.has_tag_name("comp"))
            .collect();
        if !comps.is_empty() && !comps.iter().any(|x| x.attribute("name") == Some("VEVENT")) {
            continue;
        }
        let href = n
            .children()
            .find(|x| x.has_tag_name("href"))
            .and_then(|x| x.text())
            .context("경로 오류")?;
        let cal = url.join(href)?;
        let name = props(n)
            .find(|x| x.has_tag_name("displayname"))
            .and_then(|x| x.text())
            .unwrap_or("iCloud");
        if !list.iter().any(|(a, _)| a == &cal) {
            list.push((cal, name));
            ensure!(list.len() <= 64, "캘린더 개수 초과")
        }
    }
    let first = day.with_day(1).unwrap();
    let fmt = "%Y%m%dT000000Z";
    let range = format!(
        "start='{}' end='{}'",
        (first - Days::new(1)).format(fmt),
        (first + Months::new(1) + Days::new(1)).format(fmt)
    );
    let query=format!("<c:calendar-query {NS}><d:prop><c:calendar-data><c:expand {range}/></c:calendar-data></d:prop><c:filter><c:comp-filter name='VCALENDAR'><c:comp-filter name='VEVENT'><c:time-range {range}/></c:comp-filter></c:comp-filter></c:filter></c:calendar-query>");
    let mut out = Agenda {
        count: list.len(),
        ..Default::default()
    };
    let mut count = 0;
    for (cal, name) in list {
        let (_, xml) = request(cal, 1, &query, true)?;
        let doc = Document::parse(&xml)?;
        for n in doc.descendants().filter(|x| x.has_tag_name("response")) {
            count += 1;
            ensure!(count <= 2000, "리소스 제한");
            let data = props(n)
                .find(|x| x.has_tag_name("calendar-data"))
                .and_then(|x| x.text())
                .context("일부 일정 접근 실패")?;
            parse(&mut out, data, name)?;
        }
    }
    out.events.sort_by_key(|e| (!e.all, e.start));
    Ok(out)
}
// Account maintenance runs only in an explicit user-invoked CLI process.
// Neither a password nor the response from iCloud is passed to another process.
pub fn account(connect: bool) -> Result<()> {
    use windows_sys::Win32::{
        Foundation::{GetLastError, ERROR_CANCELLED, ERROR_NOT_FOUND},
        UI::WindowsAndMessaging::*,
    };
    let mut target = wide(TARGET);
    let caption = wide("OrbitBar · iCloud 캘린더");
    unsafe {
        if connect {
            let message=wide("Apple 계정 이메일과 캘린더용 앱 전용 암호를 입력하세요. 인증에 성공하면 이 PC의 기존 캘린더 연결을 교체합니다.");
            let ui = CREDUI_INFOW {
                cbSize: std::mem::size_of::<CREDUI_INFOW>() as _,
                pszCaptionText: caption.as_ptr(),
                pszMessageText: message.as_ptr(),
                ..Default::default()
            };
            let mut user = [0u16; 256];
            let mut pass = Zeroizing::new([0u16; 256]);
            let mut save = 0;
            let code = CredUIPromptForCredentialsW(
                &ui,
                target.as_ptr(),
                ptr::null(),
                0,
                user.as_mut_ptr(),
                256,
                pass.as_mut_ptr(),
                256,
                &mut save,
                CREDUI_FLAGS_ALWAYS_SHOW_UI
                    | CREDUI_FLAGS_DO_NOT_PERSIST
                    | CREDUI_FLAGS_GENERIC_CREDENTIALS,
            );
            if code == ERROR_CANCELLED {
                return Ok(());
            }
            ensure!(code == 0, "입력 창 오류");
            let email = decode(&user);
            let password = Zeroizing::new(decode(&pass[..]));
            ensure!(
                email.contains('@')
                    && !email.contains(':')
                    && password.len() == 19
                    && password.split('-').count() == 4
                    && password
                        .split('-')
                        .all(|s| s.len() == 4 && s.bytes().all(|b| b.is_ascii_lowercase())),
                "이메일과 앱 전용 암호 형식을 확인하세요."
            );
            let size = password.encode_utf16().count() * 2;
            let _ = read_month(Local::now().date_naive(), email, password)?;
            let value = CREDENTIALW {
                Type: CRED_TYPE_GENERIC,
                TargetName: target.as_mut_ptr(),
                UserName: user.as_mut_ptr(),
                CredentialBlobSize: size as _,
                CredentialBlob: pass.as_mut_ptr().cast(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                ..Default::default()
            };
            ensure!(CredWriteW(&value, 0) != 0, "자격 증명을 저장할 수 없습니다");
        } else {
            if !crate::dock::confirm("Windows에 저장한 iCloud 캘린더 자격 증명을 삭제할까요? 같은 항목을 공유하는 앱도 연결이 해제됩니다."){return Ok(())}
            ensure!(
                CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) != 0
                    || GetLastError() == ERROR_NOT_FOUND,
                "연결 해제 실패"
            );
        }
        let done = wide(if connect {
            "연결했습니다. 달력을 다시 열어 주세요."
        } else {
            "이 PC의 연결을 해제했습니다."
        });
        MessageBoxW(
            ptr::null_mut(),
            done.as_ptr(),
            caption.as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn redirects() {
        for u in [
            "https://caldav.icloud.com.example.invalid/",
            "http://caldav.icloud.com/",
            "https://p-caldav.icloud.com/",
            "https://p20-caldav.icloud.com:444/",
        ] {
            assert!(!allowed(&Url::parse(u).unwrap()));
        }
        let mut url = Url::parse("https://p20-caldav.icloud.com/").unwrap();
        assert!(allowed(&url));
        url.set_username("test").unwrap();
        assert!(!allowed(&url));
    }
    #[test]
    fn days() {
        let e = parse_event(
            "DTSTART;VALUE=DATE:20260201\nDTEND;VALUE=DATE:20260203\nSUMMARY:X",
            "test",
        )
        .unwrap()
        .unwrap();
        assert!(e.on(NaiveDate::from_ymd_opt(2026, 2, 2).unwrap()));
        assert!(!e.on(NaiveDate::from_ymd_opt(2026, 2, 3).unwrap()));
    }
    #[test]
    fn timezone() {
        assert!(parse_event(
            "DTSTART;TZID=Asia/Seoul:20260110T110000\nDURATION:PT1H",
            "test"
        )
        .is_ok());
        assert!(parse_event("DTSTART;TZID=Nowhere:20260110T110000", "test").is_err());
        assert!(parse_event("STATUS:CANCELLED", "test").unwrap().is_none());
        assert!(parse_event("DTSTART:20260101\nRRULE:X", "test").is_err());
    }
}
