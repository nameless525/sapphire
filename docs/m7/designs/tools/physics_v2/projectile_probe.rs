#![forbid(unsafe_code)]
//! Binary32 bit patterns in, one hit time (bits) or '-' out. Used only
//! by the independent Python rational oracle in test_m7_physics_core_v2.py.
use std::io::{self, BufRead};
#[allow(dead_code)] // The probe exercises only the projectile cast.
mod sweep;

fn main() {
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut fields = line
            .split_ascii_whitespace()
            .map(|x| f32::from_bits(x.parse().unwrap()));
        let mut vec3 = || [0; 3].map(|_| fields.next().unwrap());
        let pr = sweep::SweptProjectile {
            p0: vec3(),
            vel: vec3(),
            tgt_p0: vec3(),
            tgt_vel: vec3(),
            rad_sum: fields.next().unwrap(),
        };
        match sweep::projectile(&pr, fields.next().unwrap()) {
            None => println!("-"),
            Some(t) => println!("{}", t.to_bits()),
        }
        assert!(fields.next().is_none());
    }
}
