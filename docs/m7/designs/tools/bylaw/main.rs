//! D29/D34 offline control. No owner writes, IO outside the test driver, or guests.
#![forbid(unsafe_code)]
pub mod council;
pub mod hall;

const INPUT: usize = 128;
const OUTPUT: usize = 40;

// Local fixed-width readback for a differential test. All padding must be zero.
fn query(data: &[u8; INPUT]) -> Option<[u8; OUTPUT]> {
    let (p, h, q) = (data[0] as usize, data[1] as usize, data[2] as usize);
    if p + h > 12
        || q > 12
        || data[3] != 1
        || data[4 + p * 6..76].iter().any(|x| *x != 0)
        || data[76 + h..88].iter().any(|x| *x != 0)
        || data[88 + q * 3..].iter().any(|x| *x != 0)
    {
        return None;
    }
    let mut cases = [(0, 0, 0); 12];
    for (row, raw) in cases.iter_mut().zip(data[4..4 + 6 * p].chunks_exact(6)) {
        *row = (
            u32::from_le_bytes(raw[..4].try_into().unwrap()),
            raw[4],
            raw[5],
        );
    }
    let mut requests = [(0, 0, 0); 12];
    for (row, raw) in requests
        .iter_mut()
        .zip(data[88..88 + 3 * q].chunks_exact(3))
    {
        *row = (raw[0], raw[1] as i8, raw[2] as i8);
    }
    let legal = hall::compile(&cases[..p], &data[76..76 + h])?;
    let (open, score) = council::recommend(legal, &requests[..q])?;
    let mut out = [0; OUTPUT];
    out[0] = 1;
    out[4..6].copy_from_slice(&score.to_le_bytes());
    for (dst, value) in out[8..]
        .chunks_exact_mut(8)
        .zip([legal.0, legal.1, open.0, open.1])
    {
        dst.copy_from_slice(&value.to_le_bytes());
    }
    Some(out)
}

#[cfg(not(test))]
pub fn main() -> std::io::Result<()> {
    use std::io::{Read, Write};
    let mut args = std::env::args_os().skip(1);
    match (args.next(), args.next()) {
        (None, None) => {
            let mut row = [0; INPUT];
            row[0] = 6;
            row[2] = 12;
            row[3] = 1;
            for request in row[88..124].chunks_exact_mut(3) {
                request.copy_from_slice(&[17, 3, 1]);
            }
            for (i, g) in [0, 2, 0, 1, 1, 2].iter().enumerate() {
                let offset = 4 + 6 * i;
                row[offset] = [1, 1, 2, 2, 3, 4][i];
                row[offset + 4] = *g;
                row[offset + 5] = 17;
            }
            let result = query(&row).unwrap();
            assert_eq!(&result[4..6], &48u16.to_le_bytes());
            assert_eq!(
                &result[8..],
                &0xaaaa_0000_aaaa_0000u64.to_le_bytes().repeat(4)
            );
            println!("PASS M7 bylaw 64 loads, two terms, 12 requests");
        }
        (Some(arg), None) if arg == "--cases" => {
            let mut input = std::io::stdin().lock();
            let mut output = std::io::BufWriter::new(std::io::stdout().lock());
            let mut data = [0; INPUT];
            while input.read(&mut data[..1])? != 0 {
                input.read_exact(&mut data[1..])?;
                output.write_all(&query(&data).unwrap_or([0; OUTPUT]))?;
            }
            output.flush()?;
        }
        _ => {
            eprintln!("usage: bylaw [--cases]");
            std::process::exit(2);
        }
    }
    Ok(())
}

#[test]
fn framing() {
    let mut valid = [0u8; INPUT];
    valid[3] = 1;
    assert_eq!(query(&valid).unwrap()[0], 1);
    for i in 0..INPUT {
        let mut changed = valid;
        changed[i] = 255;
        assert!(query(&changed).is_none());
    }
}
