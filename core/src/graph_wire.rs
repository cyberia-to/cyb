//! Bounded signal view preserving native proof and network bytes.
use crate::graph_session::SessionError;
use cybergraph::Signal;
use cybergraph::native::{Event, Operation, decode_operation, encode_operation};

const MAGIC: &[u8] = b"CGVIEW\x01";
const MAX: usize = foculus::frames::MAX_LEGACY_LOG_BYTES;

pub(crate) fn encode(signals: &[&Signal]) -> Result<Vec<u8>, SessionError> {
    if signals.len() > foculus::frames::MAX_LEGACY_EVENTS {
        return Err(SessionError::Malformed("signal count limit".into()));
    }
    let mut out = MAGIC.to_vec();
    for batch in signals.chunks(cybergraph::native::MAX_EVENTS) {
        let operation =
            Operation::Events(batch.iter().map(|s| Event::Signal((*s).clone())).collect());
        let encoded = encode_operation(&operation)?;
        if out.len().saturating_add(4).saturating_add(encoded.len()) > MAX {
            return Err(SessionError::Malformed("signal view byte limit".into()));
        }
        out.extend((encoded.len() as u32).to_le_bytes());
        out.extend(encoded);
    }
    Ok(out)
}

pub(crate) fn decode(bytes: &[u8]) -> Result<Vec<Signal>, SessionError> {
    if bytes.len() > MAX {
        return Err(SessionError::Malformed("signal view byte limit".into()));
    }
    let mut signals = Vec::new();
    if let Some(mut rest) = bytes.strip_prefix(MAGIC) {
        while !rest.is_empty() {
            let length = rest
                .get(..4)
                .ok_or_else(|| SessionError::Malformed("truncated view length".into()))?;
            let n = u32::from_le_bytes(length.try_into().unwrap()) as usize;
            rest = &rest[4..];
            let body = rest
                .get(..n)
                .ok_or_else(|| SessionError::Malformed("truncated view operation".into()))?;
            let Operation::Events(events) = decode_operation(body)? else {
                return Err(SessionError::Malformed(
                    "view requires signal events".into(),
                ));
            };
            for event in events {
                let Event::Signal(signal) = event else {
                    return Err(SessionError::Malformed(
                        "local credit/intent not allowed in signal view".into(),
                    ));
                };
                signals.push(signal);
            }
            if signals.len() > foculus::frames::MAX_LEGACY_EVENTS {
                return Err(SessionError::Malformed("signal count limit".into()));
            }
            rest = &rest[n..];
        }
    } else {
        for event in foculus::frames::decode_events_strict(bytes)
            .map_err(|e| SessionError::Malformed(e.to_string()))?
        {
            let foculus::CyberFrame::Signal(signal) = event else {
                return Err(SessionError::Malformed("signal batch required".into()));
            };
            signals.push(signal);
        }
    }
    Ok(signals)
}
