use crate::model::{
    classify_notification, parse_toast_xml, save_history, HistoryStore, NotifItem, NotifKind,
};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Storage::FileSystem::{
    FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
};
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub const WM_APP_NOTIFS_UPDATED: u32 = 0x8001; // WM_APP + 1

pub struct SharedState {
    pub history: HistoryStore,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    mtime: Option<SystemTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DbStamp {
    db: FileStamp,
    wal: Option<FileStamp>,
}

pub fn wpn_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("Microsoft").join("Windows").join("Notifications")
}

fn snapshot_dir() -> PathBuf {
    std::env::temp_dir().join("agy-notif-bar-snap")
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = fs::metadata(path).ok()?;
    Some(FileStamp {
        len: meta.len(),
        mtime: meta.modified().ok(),
    })
}

fn current_db_stamp(dir: &Path) -> Option<DbStamp> {
    let db = file_stamp(&dir.join("wpndatabase.db"))?;
    let wal = file_stamp(&dir.join("wpndatabase.db-wal"));
    Some(DbStamp { db, wal })
}

fn snapshot_and_query(dir: &Path) -> Result<Vec<NotifItem>, String> {
    let snap = snapshot_dir();
    fs::create_dir_all(&snap).map_err(|e| format!("create snap dir failed: {e}"))?;

    let src_db = dir.join("wpndatabase.db");
    let src_wal = dir.join("wpndatabase.db-wal");
    let src_shm = dir.join("wpndatabase.db-shm");

    let dst_db = snap.join("wpndatabase.db");
    let dst_wal = snap.join("wpndatabase.db-wal");
    let dst_shm = snap.join("wpndatabase.db-shm");

    fs::copy(&src_db, &dst_db).map_err(|e| format!("copy wpndatabase.db failed: {e}"))?;

    if src_wal.exists() {
        fs::copy(&src_wal, &dst_wal).map_err(|e| format!("copy wpndatabase.db-wal failed: {e}"))?;
    } else if dst_wal.exists() {
        let _ = fs::remove_file(&dst_wal);
    }

    if src_shm.exists() {
        fs::copy(&src_shm, &dst_shm).map_err(|e| format!("copy wpndatabase.db-shm failed: {e}"))?;
    } else if dst_shm.exists() {
        let _ = fs::remove_file(&dst_shm);
    }

    let conn = Connection::open_with_flags(&dst_db, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| format!("open sqlite failed: {e}"))?;

    let mut stmt = conn
        .prepare(
            "SELECT n.Id, coalesce(h.PrimaryId, ''), coalesce(n.Tag, ''), n.ArrivalTime, n.Payload \
             FROM Notification n \
             LEFT JOIN NotificationHandler h ON n.HandlerId = h.RecordId \
             WHERE n.Type = 'toast' AND n.Payload IS NOT NULL \
               AND lower(coalesce(h.PrimaryId, '')) LIKE '%antigravity%' \
             ORDER BY n.ArrivalTime DESC \
             LIMIT 100",
        )
        .map_err(|e| format!("prepare query failed: {e}"))?;

    let rows = stmt
        .query_map([], |row| {
            let id: i64 = row.get(0)?;
            let app_id: String = row.get(1)?;
            let tag: String = row.get(2)?;
            let arrival: i64 = row.get(3)?;
            let payload = match row.get_ref(4)? {
                ValueRef::Blob(bytes) => String::from_utf8_lossy(bytes).into_owned(),
                ValueRef::Text(bytes) => String::from_utf8_lossy(bytes).into_owned(),
                _ => String::new(),
            };
            Ok((id, app_id, tag, arrival, payload))
        })
        .map_err(|e| format!("query failed: {e}"))?;

    let mut items = Vec::new();
    for row in rows.flatten() {
        let (id, app_id, tag, arrival, payload) = row;
        if payload.is_empty() {
            continue;
        }
        let texts = parse_toast_xml(&payload);
        if texts.is_empty() {
            continue;
        }
        let mut item = classify_notification(&app_id, texts, id, &tag, arrival);
        if !item.is_antigravity() {
            continue;
        }
        if item.kind == NotifKind::Approval && item.conversation_id.is_none() {
            if let Some(m) = crate::transcript::resolve_approval_match(
                &item.body,
                item.arrival_unix_secs,
            ) {
                item.apply_conversation_info(Some(m.conversation_id), Some(m.hint));
            }
        } else if item.kind == NotifKind::Finished && item.conversation_id.is_none() {
            if let Some(title) = item.conversation_hint.as_deref() {
                if let Some(cid) = crate::transcript::resolve_finished_conversation_id(
                    title,
                    item.arrival_unix_secs,
                ) {
                    item.conversation_id = Some(cid);
                }
            }
        }
        if let Some(cid) = item.conversation_id.as_deref() {
            if let Some(view_secs) = crate::transcript::read_last_user_view_secs(cid) {
                if view_secs >= item.arrival_unix_secs {
                    item.read = true;
                }
            }
        }
        items.push(item);
    }

    Ok(items)
}

pub fn fetch_notifications() -> Result<Vec<NotifItem>, String> {
    let dir = wpn_dir();
    let mut last_err = String::new();
    for attempt in 0..3 {
        match snapshot_and_query(&dir) {
            Ok(items) => return Ok(items),
            Err(e) => {
                last_err = e;
                if attempt < 2 {
                    thread::sleep(Duration::from_millis(80));
                }
            }
        }
    }
    Err(last_err)
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn spawn_watcher(
    hwnd_raw: isize,
    shared: Arc<Mutex<SharedState>>,
    force_refresh: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
) {
    thread::spawn(move || {
        let dir = wpn_dir();
        let mut last_stamp: Option<DbStamp> = None;

        let sync_once = |last_stamp: &mut Option<DbStamp>, force: bool| {
            let stamp = current_db_stamp(&dir);
            if !force && stamp.is_some() && *last_stamp == stamp {
                return;
            }
            if let Ok(items) = fetch_notifications() {
                *last_stamp = stamp;
                let changed = {
                    if let Ok(mut guard) = shared.lock() {
                        let c = guard.history.merge_fetched(items);
                        if c {
                            save_history(&guard.history);
                        }
                        c
                    } else {
                        false
                    }
                };
                if changed || force {
                    unsafe {
                        let _ = PostMessageW(
                            HWND(hwnd_raw as *mut _),
                            WM_APP_NOTIFS_UPDATED,
                            WPARAM(if changed { 1 } else { 0 }),
                            LPARAM(0),
                        );
                    }
                }
            }
        };

        // Initial sync immediately on startup.
        sync_once(&mut last_stamp, true);

        let dir_wide = to_wide(&dir.to_string_lossy());
        let handle = unsafe {
            FindFirstChangeNotificationW(
                PCWSTR(dir_wide.as_ptr()),
                false,
                FILE_NOTIFY_CHANGE_LAST_WRITE
                    | FILE_NOTIFY_CHANGE_SIZE
                    | FILE_NOTIFY_CHANGE_FILE_NAME,
            )
            .ok()
        };

        while !stop_flag.load(Ordering::Relaxed) {
            let forced = force_refresh.swap(false, Ordering::AcqRel);
            if forced {
                sync_once(&mut last_stamp, true);
                continue;
            }

            if let Some(h) = handle {
                let res = unsafe { WaitForSingleObject(h, 3000) };
                if stop_flag.load(Ordering::Relaxed) {
                    break;
                }
                if res == WAIT_OBJECT_0 {
                    // Brief debounce so Windows finishes flushing WAL writes.
                    thread::sleep(Duration::from_millis(250));
                    sync_once(&mut last_stamp, false);
                    unsafe {
                        let _ = FindNextChangeNotification(h);
                    }
                } else {
                    // Safety poll fallback every 3s.
                    let forced_now = force_refresh.swap(false, Ordering::AcqRel);
                    sync_once(&mut last_stamp, forced_now);
                }
            } else {
                thread::sleep(Duration::from_millis(2000));
                let forced_now = force_refresh.swap(false, Ordering::AcqRel);
                sync_once(&mut last_stamp, forced_now);
            }
        }

        if let Some(h) = handle {
            unsafe {
                let _ = FindCloseChangeNotification(h);
            }
        }
    });
}

fn sync_annotations_once(shared: &Arc<Mutex<SharedState>>, backfill_ids: bool) -> bool {
    struct UnreadSnap {
        key: String,
        kind: NotifKind,
        body: String,
        conversation_hint: Option<String>,
        conversation_id: Option<String>,
        arrival_unix_secs: i64,
    }

    let snaps: Vec<UnreadSnap> = {
        let Ok(guard) = shared.lock() else {
            return false;
        };
        guard
            .history
            .items
            .iter()
            .filter(|i| !i.read && i.is_antigravity())
            .map(|i| UnreadSnap {
                key: i.key.clone(),
                kind: i.kind,
                body: i.body.clone(),
                conversation_hint: i.conversation_hint.clone(),
                conversation_id: i.conversation_id.clone(),
                arrival_unix_secs: i.arrival_unix_secs,
            })
            .collect()
    };

    if snaps.is_empty() {
        return false;
    }

    let mut backfilled: Vec<(String, String, Option<String>)> = Vec::new();
    let mut view_times: HashMap<String, i64> = HashMap::new();

    for snap in snaps {
        let mut conv_id = snap.conversation_id;
        if conv_id.is_none() && backfill_ids {
            match snap.kind {
                NotifKind::Approval => {
                    if let Some(m) = crate::transcript::resolve_approval_match(
                        &snap.body,
                        snap.arrival_unix_secs,
                    ) {
                        conv_id = Some(m.conversation_id.clone());
                        backfilled.push((snap.key, m.conversation_id, Some(m.hint)));
                    }
                }
                NotifKind::Finished => {
                    if let Some(title) = snap.conversation_hint.as_deref() {
                        if let Some(cid) = crate::transcript::resolve_finished_conversation_id(
                            title,
                            snap.arrival_unix_secs,
                        ) {
                            conv_id = Some(cid.clone());
                            backfilled.push((snap.key, cid, None));
                        }
                    }
                }
                NotifKind::Other => {}
            }
        }
        if let Some(cid) = conv_id {
            if !view_times.contains_key(&cid) {
                if let Some(vs) = crate::transcript::read_last_user_view_secs(&cid) {
                    view_times.insert(cid, vs);
                }
            }
        }
    }

    if backfilled.is_empty() && view_times.is_empty() {
        return false;
    }

    let Ok(mut guard) = shared.lock() else {
        return false;
    };
    let mut changed = false;
    for (key, cid, hint) in backfilled {
        if guard.history.set_conversation_info(&key, Some(cid), hint) {
            changed = true;
        }
    }
    if guard
        .history
        .sync_read_from_view_times(|id| view_times.get(id).copied())
    {
        changed = true;
    }
    if changed {
        save_history(&guard.history);
    }
    changed
}

pub fn spawn_annotation_watcher(
    hwnd_raw: isize,
    shared: Arc<Mutex<SharedState>>,
    stop_flag: Arc<AtomicBool>,
) {
    thread::spawn(move || {
        // Initial one-time backfill + read sync for unread items loaded from history.json.
        if sync_annotations_once(&shared, true) {
            unsafe {
                let _ = PostMessageW(
                    HWND(hwnd_raw as *mut _),
                    WM_APP_NOTIFS_UPDATED,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }

        let dirs = crate::transcript::annotation_dirs();
        let handle = dirs.first().and_then(|dir| {
            let dir_wide = to_wide(&dir.to_string_lossy());
            unsafe {
                FindFirstChangeNotificationW(
                    PCWSTR(dir_wide.as_ptr()),
                    false,
                    FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_FILE_NAME,
                )
                .ok()
            }
        });

        while !stop_flag.load(Ordering::Relaxed) {
            if let Some(h) = handle {
                let res = unsafe { WaitForSingleObject(h, 10_000) };
                if stop_flag.load(Ordering::Relaxed) {
                    break;
                }
                if res == WAIT_OBJECT_0 {
                    thread::sleep(Duration::from_millis(200));
                    if sync_annotations_once(&shared, false) {
                        unsafe {
                            let _ = PostMessageW(
                                HWND(hwnd_raw as *mut _),
                                WM_APP_NOTIFS_UPDATED,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                    unsafe {
                        let _ = FindNextChangeNotification(h);
                    }
                } else if sync_annotations_once(&shared, false) {
                    unsafe {
                        let _ = PostMessageW(
                            HWND(hwnd_raw as *mut _),
                            WM_APP_NOTIFS_UPDATED,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            } else {
                thread::sleep(Duration::from_millis(10_000));
                if stop_flag.load(Ordering::Relaxed) {
                    break;
                }
                if sync_annotations_once(&shared, false) {
                    unsafe {
                        let _ = PostMessageW(
                            HWND(hwnd_raw as *mut _),
                            WM_APP_NOTIFS_UPDATED,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            }
        }

        if let Some(h) = handle {
            unsafe {
                let _ = FindCloseChangeNotification(h);
            }
        }
    });
}
