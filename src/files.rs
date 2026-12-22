use std::path::PathBuf;

use reqwest::Url;

pub struct FilePicker {
    pub title: &'static str,
    pub accept: &'static str,
    pub filter: Option<FileFilter>,
}

pub struct FileFilter {
    pub name: &'static str,
    pub mime_types: &'static [&'static str],
    pub globs: &'static [&'static str],
}

impl FilePicker {
    // Empty when the user dismissed the picker.
    #[cfg(target_os = "linux")]
    pub async fn pick(self) -> anyhow::Result<Vec<PathBuf>> {
        use anyhow::Context as _;
        use ashpd::desktop::file_chooser::{FileFilter, OpenFileRequest};

        let filter = self.filter.map(|filter| {
            let named = FileFilter::new(filter.name);
            let typed = filter.mime_types.iter().fold(named, |f, m| f.mimetype(m));
            filter.globs.iter().fold(typed, |f, glob| f.glob(glob))
        });
        let request = OpenFileRequest::default()
            .title(self.title)
            .accept_label(self.accept)
            .modal(true)
            .multiple(true)
            .filters(filter)
            .send()
            .await
            .context("Couldn't open the file picker")?;
        let selection = match request.response() {
            Ok(selection) => selection,
            // A failed portal response also counts as a dismissal.
            Err(ashpd::Error::Response(_)) => return Ok(Vec::new()),
            Err(error) => return Err(error).context("Couldn't select files"),
        };
        Ok(selection
            .uris()
            .iter()
            .filter_map(|uri| local_path(uri.as_str()))
            .collect())
    }

    #[cfg(not(target_os = "linux"))]
    pub async fn pick(self) -> anyhow::Result<Vec<PathBuf>> {
        anyhow::bail!("There is no file picker on this platform. Drop the file here instead.")
    }
}

pub fn local_path(uri: &str) -> Option<PathBuf> {
    Url::parse(uri).ok()?.to_file_path().ok()
}
