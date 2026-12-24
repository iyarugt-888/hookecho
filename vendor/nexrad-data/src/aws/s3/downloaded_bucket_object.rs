use crate::aws::s3::bucket_object::BucketObject;

/// hookecho patch: when one response arrived, on the client's UTC clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Arrival {
    /// The status line and headers were in. The first byte came no later than this.
    pub first_byte: chrono::DateTime<chrono::Utc>,
    /// The whole body was in.
    pub complete: chrono::DateTime<chrono::Utc>,
}

/// A bucket object returned from an S3 list objects request.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DownloadedBucketObject {
    /// The metadata of the object.
    pub metadata: BucketObject,
    /// The object data.
    pub data: Vec<u8>,
    /// hookecho patch: when the response arrived, on this machine's UTC clock.
    pub arrival: Arrival,
}
