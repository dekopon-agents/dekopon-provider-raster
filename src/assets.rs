//! Files in and reusable files out, through the broker's handles.
use crate::{MAX_INPUT_BYTES, RasterError};
use dekopon_provider_sdk::{asset::Encoding, provider::Assets};

pub(crate) fn read(assets: &Assets, source: &str) -> Result<Vec<u8>, RasterError> {
    let handle = assets.open(source).map_err(RasterError::Broker)?;
    let info = handle.info();
    let bytes = info.stored_bytes.map_or(0, |stored| match info.encoding {
        Encoding::Identity => stored,
        Encoding::Base64 => stored / 4 * 3,
    });
    if bytes > MAX_INPUT_BYTES {
        return Err(RasterError::TooHeavy {
            source: source.to_owned(),
            bytes,
        });
    }
    handle.read_all().map_err(RasterError::Broker)
}

/// Joins the chat's files. Sending it is another command's job.
pub(crate) fn attach(assets: &Assets, content_type: &str, bytes: &[u8]) -> Result<(), RasterError> {
    let writer = assets
        .allocate(content_type, Encoding::Identity)
        .map_err(RasterError::Broker)?;
    writer.write_all(bytes).map_err(RasterError::Broker)?;
    assets.attach(writer).map_err(RasterError::Broker)?;
    Ok(())
}
