use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use gpui::{Image, ImageFormat};

const MAX_SINGLE: usize = 10 * 1024 * 1024;
const MAX_TOTAL: usize = 24 * 1024 * 1024;
const MAX_COUNT: usize = 4;

#[derive(Clone)]
pub(super) struct Attachment {
    pub id: String,
    pub name: String,
    pub image: Arc<Image>,
}

impl Attachment {
    pub fn data_url(&self) -> String {
        let mime = mime_for_format(&self.image.format);
        format!("data:{mime};base64,{}", STANDARD.encode(&self.image.bytes))
    }
}

pub(super) fn valid_remote(url: &str) -> bool {
    url.get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"))
        && url[8..]
            .split(['/', '?', '#'])
            .next()
            .is_some_and(|host| !host.is_empty() && !host.contains('@') && !host.contains('\\'))
}

fn mime_for_format(format: &ImageFormat) -> &'static str {
    match format {
        ImageFormat::Jpeg => "image/jpeg",
        ImageFormat::Gif => "image/gif",
        ImageFormat::Webp => "image/webp",
        _ => "image/png",
    }
}

pub(super) fn inline(value: &str) -> Option<Arc<Image>> {
    if value.len() > MAX_TOTAL.div_ceil(3) * 4 + 30 {
        return None;
    }
    let declared_and_payload = value
        .strip_prefix("data:")
        .and_then(|value| value.split_once(";base64,"));
    let payload = declared_and_payload.map_or(value, |(_, payload)| payload);
    let bytes = STANDARD.decode(payload).ok()?;
    let image = from_bytes(bytes).ok()?;
    if let Some((declared, _)) = declared_and_payload
        && !mime_for_format(&image.format).eq_ignore_ascii_case(declared)
    {
        return None;
    }
    Some(Arc::new(image))
}

fn from_bytes(bytes: Vec<u8>) -> Result<Image, String> {
    let format = match image::guess_format(&bytes) {
        Ok(image::ImageFormat::Png) => ImageFormat::Png,
        Ok(image::ImageFormat::Jpeg) => ImageFormat::Jpeg,
        Ok(image::ImageFormat::Gif) => ImageFormat::Gif,
        Ok(image::ImageFormat::WebP) => ImageFormat::Webp,
        _ => return Err("Attach a PNG, JPEG, GIF, or WebP image.".into()),
    };
    Ok(Image::from_bytes(format, bytes))
}

pub(super) fn remote(url: &str) -> Result<Arc<Image>, String> {
    if !valid_remote(url) {
        return Err("This image is unavailable.".into());
    }
    let output = Command::new("/usr/bin/curl")
        .args([
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--max-redirs",
            "4",
            "--max-time",
            "25",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-filesize",
            "25165824",
            "--",
        ])
        .arg(url)
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() || output.stdout.len() > MAX_TOTAL {
        return Err("Could not load the image.".into());
    }
    from_bytes(output.stdout).map(Arc::new)
}

pub(super) enum ImageInput {
    Path(PathBuf),
    Clipboard(Image),
}

impl ImageInput {
    fn read(self) -> Result<(String, Vec<u8>), String> {
        match self {
            Self::Path(path) => {
                let size = fs::metadata(&path).map_err(|error| error.to_string())?;
                if !size.is_file() {
                    return Err("Choose an image file.".into());
                }
                if size.len() > MAX_SINGLE as u64 {
                    return Err("Each image must be 10 MiB or smaller.".into());
                }
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let mut bytes = Vec::new();
                use std::io::Read;
                fs::File::open(&path)
                    .map_err(|error| error.to_string())?
                    .take((MAX_SINGLE + 1) as u64)
                    .read_to_end(&mut bytes)
                    .map_err(|error| error.to_string())?;
                Ok((name, bytes))
            }
            Self::Clipboard(image) => Ok(("Pasted image".into(), image.bytes)),
        }
    }
}

pub(super) fn attachments(
    inputs: Vec<ImageInput>,
    count: usize,
    mut size: usize,
) -> (Vec<Attachment>, Option<String>) {
    let mut accepted = Vec::new();
    let mut error = None;
    for input in inputs {
        if count + accepted.len() >= MAX_COUNT {
            error = Some("Attach up to four images per message.".into());
            break;
        }
        let result = input.read().and_then(|(name, bytes)| {
            if bytes.len() > MAX_SINGLE {
                return Err("Each image must be 10 MiB or smaller.".into());
            }
            if size + bytes.len() > MAX_TOTAL {
                return Err("Image attachments exceed 24 MiB in total.".into());
            }
            let image = Arc::new(from_bytes(bytes)?);
            size += image.bytes.len();
            Ok(Attachment {
                id: uuid::Uuid::new_v4().to_string(),
                name,
                image,
            })
        });
        match result {
            Ok(attachment) => accepted.push(attachment),
            Err(message) => error = Some(message),
        }
    }
    (accepted, error)
}

pub(super) fn relative_file(root: &Path, path: &str) -> Option<String> {
    let target = Path::new(path);
    let target = if target.is_absolute() {
        target.strip_prefix(root).ok()?
    } else {
        target
    };
    if target.components().any(|component| {
        matches!(
            component,
            std::path::Component::ParentDir
                | std::path::Component::RootDir
                | std::path::Component::Prefix(_)
        )
    }) {
        return None;
    }
    let relative = target.to_str()?.trim_start_matches("./");
    (!relative.is_empty()).then(|| relative.to_owned())
}
