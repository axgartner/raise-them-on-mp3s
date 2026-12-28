use regex::Regex;
use serde_json::Value;
use std::{
    collections::HashMap,
    io::ErrorKind,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::LazyLock,
};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
use url::Url;

#[derive(Clone, Default)]
pub struct Tags {
    pub artist: String,
    pub title: String,
    pub album: String,
    pub source: String,
}

#[derive(Clone)]
pub enum Source {
    File(PathBuf),
    YouTube(String),
}

impl Source {
    pub fn youtube(input: &str) -> Result<Self, String> {
        let invalid = || "Enter an HTTPS link to a single YouTube video.".to_owned();
        let url = Url::parse(input.trim()).map_err(|_| invalid())?;
        if url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
        {
            return Err(invalid());
        }
        let id = match url.host_str() {
            Some("youtu.be") => Some(url.path().trim_start_matches('/').into()),
            Some("youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com") => {
                match url.path() {
                    "/watch" => url.query_pairs().find(|(k, _)| k == "v").map(|(_, v)| v),
                    path => path
                        .strip_prefix("/shorts/")
                        .or_else(|| path.strip_prefix("/embed/"))
                        .map(Into::into),
                }
            }
            _ => None,
        }
        .filter(|id| {
            id.len() == 11
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
        .ok_or_else(invalid)?;
        Ok(Self::YouTube(format!(
            "https://www.youtube.com/watch?v={id}"
        )))
    }

    pub fn inspect(&self) -> Result<Tags, String> {
        match self {
            Self::File(path) => {
                let info = probe(path)?;
                let field = |key: &str| {
                    info["format"]["tags"].as_object().and_then(|tags| {
                        tags.iter()
                            .find(|(k, _)| k.eq_ignore_ascii_case(key))
                            .and_then(|(_, v)| text(v))
                    })
                };
                let name = path
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .unwrap_or("Untitled");
                let (artist, title) = guess(name, field("artist"), field("title"), None);
                Ok(Tags {
                    artist: field("artist").unwrap_or(&artist).to_owned(),
                    title: field("title").unwrap_or(&title).to_owned(),
                    album: field("album").unwrap_or_default().into(),
                    source: field("source").unwrap_or_default().into(),
                })
            }
            Self::YouTube(url) => {
                let info: Value = serde_json::from_slice(&run("yt-dlp", |cmd| {
                    cmd.args([
                        "--ignore-config",
                        "--no-playlist",
                        "--skip-download",
                        "--dump-single-json",
                        "--",
                        url,
                    ]);
                })?)
                .map_err(|e| format!("Invalid YouTube metadata: {e}"))?;
                let name = text(&info["title"]).ok_or("YouTube returned no video title.")?;
                let (artist, title) = guess(
                    name,
                    text(&info["artist"]),
                    text(&info["track"]),
                    text(&info["channel"]).or_else(|| text(&info["uploader"])),
                );
                Ok(Tags {
                    artist,
                    title,
                    album: text(&info["album"]).unwrap_or_default().into(),
                    source: url.clone(),
                })
            }
        }
    }

    pub fn save(
        &self,
        tags: &Tags,
        cover: Option<&Path>,
        folder: &Path,
    ) -> Result<PathBuf, String> {
        match self {
            Self::File(path) => export(path, tags, cover, folder),
            Self::YouTube(url) => {
                destination(tags, folder)?;
                let work = tempfile::tempdir()
                    .map_err(|e| format!("Couldn't create download folder: {e}"))?;
                let input = work.path().join("audio");
                run("yt-dlp", |cmd| {
                    cmd.args([
                        "--ignore-config",
                        "--no-playlist",
                        "--no-progress",
                        "--format",
                        "bestaudio/best",
                        "--output",
                    ])
                    .arg(&input)
                    .args(["--", url]);
                })?;
                export(&input, tags, cover, folder)
            }
        }
    }
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn run(tool: &str, configure: impl Fn(&mut Command)) -> Result<Vec<u8>, String> {
    let bundled = bundled_dir();
    let launch = |path: &Path| {
        let mut cmd = Command::new(path);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        if tool == "yt-dlp"
            && let Some(dir) = &bundled
        {
            let mut deno = std::ffi::OsString::from("deno:");
            deno.push(tool_path(dir, "deno"));
            cmd.arg("--ffmpeg-location")
                .arg(dir)
                .args(["--no-js-runtimes", "--js-runtimes"])
                .arg(deno);
        }
        configure(&mut cmd);
        cmd.stdin(Stdio::null()).output()
    };
    let path = bundled
        .as_ref()
        .map_or_else(|| PathBuf::from(tool), |dir| tool_path(dir, tool));
    let mut result = launch(&path);
    if bundled.is_none()
        && cfg!(target_os = "macos")
        && result
            .as_ref()
            .is_err_and(|e| e.kind() == ErrorKind::NotFound)
    {
        for dir in ["/opt/homebrew/bin", "/usr/local/bin"] {
            let path = Path::new(dir).join(tool);
            if path.is_file() {
                result = launch(&path);
                break;
            }
        }
    }
    let output = result.map_err(|e| {
        if bundled.is_some() {
            format!("Couldn't run bundled {tool}: {e}. Reinstall MusicGrab if the download is incomplete.")
        } else if e.kind() == ErrorKind::NotFound {
            format!("{tool} not found. Install it and make sure it's on your PATH.")
        } else {
            format!("Couldn't run {tool}: {e}")
        }
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail: String = stderr.trim().chars().take(900).collect();
        return Err(format!("{tool} failed ({}): {detail}", output.status));
    }
    Ok(output.stdout)
}

fn probe(path: &Path) -> Result<Value, String> {
    if !path.is_file() {
        return Err(format!("Audio file not found: {}", path.display()));
    }
    let bytes = run("ffprobe", |cmd| {
        cmd.args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file,pipe",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=codec_name:format_tags",
            "-of",
            "json",
            "-i",
        ])
        .arg(path);
    })?;
    let info: Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("Invalid audio metadata: {e}"))?;
    if info["streams"][0]["codec_name"].is_null() {
        return Err("The input has no audio stream.".into());
    }
    Ok(info)
}

fn filename(artist: &str, title: &str) -> String {
    let title = title.trim();
    let artist = artist.trim();
    let name = if artist.is_empty() || artist == "Unknown Artist" {
        title.to_owned()
    } else {
        format!("{artist} - {title}")
    };
    let name: String = name
        .chars()
        .filter(|c| !c.is_control() && !"<>:\"/\\|?*".contains(*c))
        .collect();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = name[..name.floor_char_boundary(160)].trim_matches([' ', '.']);
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let prefix = match stem.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6"
        | "COM7" | "COM8" | "COM9" | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6"
        | "LPT7" | "LPT8" | "LPT9" => "_",
        _ => "",
    };
    format!(
        "{prefix}{}.mp3",
        if name.is_empty() { "untitled" } else { name }
    )
}

fn destination(tags: &Tags, folder: &Path) -> Result<PathBuf, String> {
    if tags.title.trim().is_empty() {
        return Err("Enter a title before saving.".into());
    }
    if !folder.is_dir() {
        return Err("Choose an existing output folder.".into());
    }
    let path = folder.join(filename(&tags.artist, &tags.title));
    if path.symlink_metadata().is_ok() {
        return Err(format!(
            "{} already exists. Change the title or output folder.",
            path.display()
        ));
    }
    Ok(path)
}

fn export(
    input: &Path,
    tags: &Tags,
    cover: Option<&Path>,
    folder: &Path,
) -> Result<PathBuf, String> {
    let output = destination(tags, folder)?;
    let info = probe(input)?;
    let mp3 = info["streams"][0]["codec_name"] == "mp3";
    let staged = tempfile::NamedTempFile::new_in(folder)
        .map_err(|e| format!("Couldn't create MP3 in {}: {e}", folder.display()))?;
    run("ffmpeg", |cmd| {
        cmd.args([
            "-v",
            "error",
            "-y",
            "-protocol_whitelist",
            "file,pipe",
            "-i",
        ])
        .arg(input);
        if let Some(cover) = cover {
            cmd.args(["-protocol_whitelist", "file,pipe", "-i"])
                .arg(cover);
        }
        cmd.args([
            "-map",
            "0:a:0",
            "-map_metadata",
            "-1",
            "-c:a",
            if mp3 { "copy" } else { "libmp3lame" },
        ]);
        if !mp3 {
            cmd.args(["-q:a", "0"]);
        }
        if cover.is_some() {
            cmd.args([
                "-map",
                "1:v:0",
                "-vf",
                "crop=min(iw\\,ih):min(iw\\,ih),scale=800:800,setsar=1",
                "-c:v",
                "mjpeg",
                "-threads:v",
                "1",
                "-frames:v",
                "1",
                "-disposition:v",
                "attached_pic",
                "-metadata:s:v",
                "title=Cover",
                "-metadata:s:v",
                "comment=Cover (front)",
            ]);
        }
        for (key, value) in [
            ("artist", &tags.artist),
            ("album_artist", &tags.artist),
            ("title", &tags.title),
            ("album", &tags.album),
            ("Source", &tags.source),
        ] {
            cmd.arg("-metadata").arg(format!("{key}={}", value.trim()));
        }
        cmd.args(["-id3v2_version", "3", "-f", "mp3"])
            .arg(staged.path());
    })?;
    staged.persist_noclobber(&output).map_err(|e| {
        if e.error.kind() == ErrorKind::AlreadyExists {
            format!(
                "{} already exists. Nothing was overwritten.",
                output.display()
            )
        } else {
            format!("Couldn't save {}: {}", output.display(), e.error)
        }
    })?;
    Ok(output)
}

static BANDS: LazyLock<HashMap<String, &str>> = LazyLock::new(|| {
    include_str!("../bands.txt")
        .lines()
        .map(|name| (normalize(name), name))
        .collect()
});
static SEPARATOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+[-–—|]\s+").unwrap());
static SUFFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\s*[-–—|]\s*(?:official(?: music)? video|official audio|lyrics? video)\s*$")
        .unwrap()
});
static BRACKETS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*(?:\([^)]+\)|\[[^\]]+\])").unwrap());
static NOISE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:official (?:music |lyric )?video|official audio|lyrics? video|music video|visuali[sz]er|remaster(?:ed)?|full album|high quality|vevo|live at|4k|hd|hq|\d{3,4}p)\b|^(?:audio(?: only)?|lyrics?)$").unwrap()
});
static CHANNEL_NOISE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:topic|official|music|vevo|tv)\b").unwrap());

fn normalize(s: &str) -> String {
    s.replace('&', " and ")
        .nfkd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn band(s: &str) -> Option<&'static str> {
    let key = normalize(s);
    BANDS
        .get(&key)
        .or_else(|| BANDS.get(&format!("the {key}")))
        .copied()
}

fn clean(s: &str) -> String {
    let s = BRACKETS.replace_all(s, |caps: &regex::Captures<'_>| {
        let part = caps.get(0).unwrap().as_str();
        if NOISE.is_match(part.trim().trim_matches(['(', ')', '[', ']']).trim()) {
            "".to_owned()
        } else {
            part.to_owned()
        }
    });
    SUFFIX
        .replace(&s, "")
        .trim_matches(|c: char| c.is_whitespace() || "-–—|:".contains(c))
        .to_owned()
}

fn guess(
    name: &str,
    artist: Option<&str>,
    track: Option<&str>,
    channel: Option<&str>,
) -> (String, String) {
    let name = clean(name);
    let dash = SEPARATOR.find(&name);
    let parts = dash
        .as_ref()
        .map(|sep| (&name[..sep.start()], &name[sep.end()..]))
        .or_else(|| name.split_once(": "))
        .map(|(left, right)| [left.trim(), right.trim()])
        .filter(|parts| parts.iter().all(|part| !part.is_empty()));
    let pair = |parts: [&str; 2], i: usize, who: &str| (who.to_owned(), parts[1 - i].to_owned());
    if let Some(parts) = parts {
        for i in [0, 1] {
            if let Some(who) = band(parts[i]) {
                return pair(parts, i, who);
            }
        }
    }
    if let Some((who, title)) = artist.zip(track) {
        return (band(who).unwrap_or(who).to_owned(), clean(title));
    }
    if let Some(who) = artist.and_then(band) {
        return (who.to_owned(), name);
    }
    for (i, _) in name
        .match_indices(char::is_whitespace)
        .take(8)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        let prefix = name[..i].trim();
        if prefix.len() >= 9
            && prefix.split_whitespace().count() > 1
            && let Some(who) = band(prefix)
        {
            return (who.to_owned(), clean(&name[i..]));
        }
    }
    if let Some(parts) = parts {
        if let Some(channel) = channel {
            let key = normalize(&CHANNEL_NOISE.replace_all(channel, " ")).replace(' ', "");
            let key = key
                .strip_suffix("vevo")
                .or_else(|| key.strip_suffix("official"))
                .unwrap_or(&key);
            for i in [0, 1] {
                if normalize(parts[i]).replace(' ', "") == key {
                    return pair(parts, i, parts[i]);
                }
            }
        }
        if dash.is_some() {
            return pair(parts, 0, parts[0]);
        }
    }
    (
        artist.unwrap_or("Unknown Artist").to_owned(),
        track.map(clean).unwrap_or(name),
    )
}

fn tool_path(dir: &Path, tool: &str) -> PathBuf {
    dir.join(format!("{tool}{}", std::env::consts::EXE_SUFFIX))
}

#[cfg(all(windows, feature = "bundled-windows"))]
static TOOLS: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

#[cfg(all(windows, feature = "bundled-windows"))]
pub fn install_tools() -> std::io::Result<tempfile::TempDir> {
    let dir = tempfile::Builder::new()
        .prefix("musicgrab-tools-")
        .tempdir()?;
    for (name, data) in [
        (
            "ffmpeg",
            include_bytes!(concat!(env!("MUSICGRAB_TOOLS"), "/ffmpeg.exe")).as_slice(),
        ),
        (
            "ffprobe",
            include_bytes!(concat!(env!("MUSICGRAB_TOOLS"), "/ffprobe.exe")).as_slice(),
        ),
        (
            "yt-dlp",
            include_bytes!(concat!(env!("MUSICGRAB_TOOLS"), "/yt-dlp.exe")).as_slice(),
        ),
        (
            "deno",
            include_bytes!(concat!(env!("MUSICGRAB_TOOLS"), "/deno.exe")).as_slice(),
        ),
    ] {
        std::fs::write(tool_path(dir.path(), name), data)?;
    }
    TOOLS
        .set(dir.path().to_owned())
        .expect("tools installed twice");
    Ok(dir)
}

fn bundled_dir() -> Option<PathBuf> {
    #[cfg(all(windows, feature = "bundled-windows"))]
    {
        TOOLS.get().cloned()
    }
    #[cfg(target_os = "macos")]
    {
        let exe = std::env::current_exe().ok()?;
        let macos = exe.parent()?;
        let contents = macos.parent()?;
        let app = contents.parent()?;
        (macos.ends_with("MacOS")
            && contents.ends_with("Contents")
            && app.extension().is_some_and(|ext| ext == "app"))
        .then(|| contents.join("Resources/bin"))
    }
    #[cfg(not(any(target_os = "macos", all(windows, feature = "bundled-windows"))))]
    {
        None
    }
}

pub mod smoke;

#[cfg(test)]
mod tests;
