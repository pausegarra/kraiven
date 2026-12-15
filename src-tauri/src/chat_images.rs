use crate::{
    files,
    store::{message, Result},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::fs::File;
use std::io::Read;
use std::path::Path;

const MAX_ATTACHMENT: usize = 10 * 1024 * 1024;
const MAX_INPUT_BYTES: usize = 24 * 1024 * 1024;
const MAX_IMAGE: u64 = 24 * 1024 * 1024;

fn mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else {
        None
    }
}

pub fn turn_input(text: String, images: Vec<String>) -> Result<Vec<Value>> {
    if images.len() > 4 {
        return Err("Attach up to four images per message.".into());
    }
    let mut total_bytes = 0;
    let mut input = Vec::with_capacity(images.len() + 1);
    if !text.trim().is_empty() {
        input.push(json!({ "type": "text", "text": text, "text_elements": [] }));
    }
    for url in images {
        let (header, encoded) = url.split_once(',').ok_or("Invalid image attachment.")?;
        let expected = header
            .strip_prefix("data:")
            .and_then(|header| header.strip_suffix(";base64"))
            .ok_or("Invalid image attachment.")?;
        if encoded.len() > MAX_ATTACHMENT.div_ceil(3) * 4 {
            return Err("An attachment exceeds 10 MiB.".into());
        }
        let bytes = STANDARD
            .decode(encoded)
            .map_err(|_| "Invalid image attachment.")?;
        if mime(&bytes) != Some(expected) {
            return Err("Attach a PNG, JPEG, GIF, or WebP image.".into());
        }
        if bytes.len() > MAX_ATTACHMENT {
            return Err("An attachment exceeds 10 MiB.".into());
        }
        total_bytes += bytes.len();
        if total_bytes > MAX_INPUT_BYTES {
            return Err("Image attachments exceed 24 MiB in total.".into());
        }
        input.push(json!({ "type": "image", "url": url }));
    }
    if input.is_empty() {
        return Err("Write a message or attach an image.".into());
    }
    Ok(input)
}

pub fn read_local(directory: &Path, profile: &Path, path: &str) -> Result<String> {
    let path = Path::new(path);
    let output_root = profile.join("generated_images");
    let resolved = if path.is_absolute() && path.starts_with(&output_root) {
        let resolved = path.canonicalize().map_err(message)?;
        if !resolved.starts_with(&output_root) {
            return Err("This image is outside the Codex image folder.".into());
        }
        resolved
    } else {
        let relative = if path.is_absolute() {
            path.strip_prefix(directory)
                .map_err(|_| "This image is outside the workspace.")?
        } else {
            path.strip_prefix(".").unwrap_or(path)
        }
        .to_str()
        .ok_or("Unsupported image path.")?;
        let resolved = files::resolve(directory, relative, false)?;
        let canonical = resolved.canonicalize().map_err(message)?;
        if canonical != resolved {
            return Err("This image path has changed.".into());
        }
        canonical
    };

    let file = File::open(resolved).map_err(message)?;
    let metadata = file.metadata().map_err(message)?;
    if !metadata.is_file() || metadata.len() > MAX_IMAGE {
        return Err("The viewer supports images up to 24 MiB.".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_IMAGE + 1)
        .read_to_end(&mut bytes)
        .map_err(message)?;
    if bytes.len() as u64 > MAX_IMAGE {
        return Err("The viewer supports images up to 24 MiB.".into());
    }
    let kind = mime(&bytes).ok_or("This file is not a PNG, JPEG, GIF, or WebP image.")?;
    Ok(format!("data:{kind};base64,{}", STANDARD.encode(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_image_only_turns_and_checks_media_types() {
        let data = "data:image/png;base64,iVBORw0KGgo=";
        let input = turn_input(String::new(), vec![data.into()]).unwrap();
        assert_eq!(input, vec![json!({"type": "image", "url": data})]);
        assert!(turn_input(
            String::new(),
            vec!["data:image/svg+xml;base64,iVBORw0KGgo=".into()]
        )
        .is_err());
    }

    #[test]
    fn image_preview_reads_only_project_and_generated_images() {
        let project_folder = tempfile::tempdir().unwrap();
        let profile_folder = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let directory = project_folder.path().canonicalize().unwrap();
        let profile = profile_folder.path().canonicalize().unwrap();
        let png = b"\x89PNG\r\n\x1a\n";
        std::fs::write(directory.join("plot.png"), png).unwrap();
        let generated = profile.join("generated_images");
        std::fs::create_dir(&generated).unwrap();
        let generated_file = generated.join("plot.png");
        std::fs::write(&generated_file, png).unwrap();
        let outside_file = outside.path().join("plot.png");
        std::fs::write(&outside_file, png).unwrap();
        let expected = "data:image/png;base64,iVBORw0KGgo=";
        assert_eq!(
            read_local(&directory, &profile, "./plot.png").unwrap(),
            expected
        );
        assert_eq!(
            read_local(&directory, &profile, generated_file.to_str().unwrap()).unwrap(),
            expected
        );
        assert!(read_local(&directory, &profile, outside_file.to_str().unwrap()).is_err());
    }
}
