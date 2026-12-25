use hub_protocol::key::PublicKey;
use p256::ecdsa::{Signature, VerifyingKey};

const COORDINATE_BYTES: usize = 32;
const PUBLIC_P256_MAGIC: [u8; 4] = *b"ECS1";
const UNCOMPRESSED: u8 = 4;

#[must_use]
pub fn from_coordinates(x: &[u8], y: &[u8]) -> Option<PublicKey> {
    if x.len() != COORDINATE_BYTES || y.len() != COORDINATE_BYTES {
        return None;
    }
    let point = [&[UNCOMPRESSED][..], x, y].concat();
    let verifying = VerifyingKey::from_sec1_bytes(&point).ok()?;
    PublicKey::from_verifying(verifying).ok()
}

#[must_use]
pub fn from_key_blob(blob: &[u8]) -> Option<PublicKey> {
    let (magic, rest) = blob.split_first_chunk::<4>()?;
    let (length, point) = rest.split_first_chunk::<4>()?;
    let length = usize::try_from(u32::from_le_bytes(*length)).ok()?;
    if *magic != PUBLIC_P256_MAGIC || length != COORDINATE_BYTES {
        return None;
    }
    let (x, y) = point.split_at_checked(COORDINATE_BYTES)?;
    from_coordinates(x, y)
}

#[must_use]
pub fn signature_der(fixed: &[u8]) -> Option<Vec<u8>> {
    let signature = Signature::from_slice(fixed).ok()?;
    Some(signature.to_der().as_bytes().to_vec())
}

#[cfg(test)]
mod tests {
    use hub_identity::signer::Signer as _;
    use hub_testing::signer;

    use super::*;

    fn blob() -> (PublicKey, Vec<u8>) {
        let key = signer(5).public_key().clone();
        let point = &key.spki()[key.spki().len() - 64..];
        let blob = [&b"ECS1"[..], &32_u32.to_le_bytes(), point].concat();
        (key, blob)
    }

    #[test]
    fn a_p256_blob_gives_the_same_key() {
        let (key, blob) = blob();
        assert_eq!(from_key_blob(&blob), Some(key));
    }

    #[test]
    fn other_curves_lengths_and_points_are_refused() {
        let (_, blob) = blob();
        let mut other_curve = blob.clone();
        other_curve[3] = b'3';
        let mut off_curve = blob.clone();
        off_curve[20] ^= 1;
        let longer = [&blob[..], &[0]].concat();
        for wrong in [&other_curve, &off_curve, &longer, &blob[..71].to_vec()] {
            assert_eq!(from_key_blob(wrong), None);
        }
        assert_eq!(from_key_blob(&[]), None);
    }

    #[test]
    fn a_fixed_signature_becomes_the_der_form() {
        let der = signer(5).sign_der(b"message").expect("signature");
        let fixed = Signature::from_der(&der).expect("signature").to_bytes();
        assert_eq!(signature_der(&fixed), Some(der));
        assert_eq!(signature_der(&fixed[1..]), None);
        assert_eq!(signature_der(&[0; 64]), None);
    }
}
