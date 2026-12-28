use crate::aws::archive::identifier::Identifier;
use crate::aws::archive::ARCHIVE_BUCKET;
use crate::aws::s3::{download_object, open_object};
use crate::result::aws::AWSError::{DateTime, InvalidSiteIdentifier};
use crate::volume::File;

/// Download a data file specified by its metadata. Returns the downloaded file's encoded contents
/// which may then need to be decompressed and decoded.
pub async fn download_file(identifier: Identifier) -> crate::result::Result<File> {
    let key = object_key(&identifier)?;
    let downloaded_object = download_object(ARCHIVE_BUCKET, &key).await?;

    Ok(File::new(downloaded_object.data))
}

/// hookecho patch: [`download_file`] with the body still to be read, so it can be decoded as it
/// arrives, and taken up again from byte `from` of the version `tag` names after a broken link.
pub async fn open_file(
    identifier: &Identifier,
    from: Option<(u64, &str)>,
) -> crate::result::Result<reqwest::Response> {
    open_object(ARCHIVE_BUCKET, &object_key(identifier)?, from).await
}

fn object_key(identifier: &Identifier) -> crate::result::Result<String> {
    let date = identifier
        .date_time()
        .ok_or_else(|| DateTime(identifier.name().to_string()))?;

    let site = identifier
        .site()
        .ok_or_else(|| InvalidSiteIdentifier(identifier.name().to_string()))?;

    Ok(format!(
        "{}/{}/{}",
        date.format("%Y/%m/%d"),
        site,
        identifier.name()
    ))
}
