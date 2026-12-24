use crate::aws::realtime::{Chunk, ChunkIdentifier, REALTIME_BUCKET};
use crate::aws::s3::download_object;
use crate::aws::s3::downloaded_bucket_object::Arrival;

/// Downloads the specified chunk from the real-time NEXRAD data bucket.
pub async fn download_chunk<'a>(
    site: &str,
    chunk_id: &ChunkIdentifier,
) -> crate::result::Result<(ChunkIdentifier, Chunk<'a>)> {
    download_chunk_timed(site, chunk_id)
        .await
        .map(|(id, chunk, _)| (id, chunk))
}

/// hookecho patch: [`download_chunk`], with when the response arrived.
pub async fn download_chunk_timed<'a>(
    site: &str,
    chunk_id: &ChunkIdentifier,
) -> crate::result::Result<(ChunkIdentifier, Chunk<'a>, Arrival)> {
    let key = format!(
        "{}/{}/{}",
        site,
        chunk_id.volume().as_number(),
        chunk_id.name()
    );

    let downloaded_object = download_object(REALTIME_BUCKET, &key).await?;

    Ok((
        ChunkIdentifier::from_name(
            site.to_string(),
            *chunk_id.volume(),
            chunk_id.name().to_string(),
            downloaded_object.metadata.last_modified,
        )?,
        Chunk::new(downloaded_object.data)?,
        downloaded_object.arrival,
    ))
}
