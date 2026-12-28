use super::super::EMPTY;
use super::*;

#[test]
fn private_prefix_stream() {
    let mut trace = Trace {
        initial: [EMPTY; 160],
        period: 4,
        days: 7,
        jump: 2,
        remove: None,
    };
    trace.initial[..3].fill(2);
    verify::<160, 3>(&trace);

    // Cut ends are exclusive. The last, shortened cut still pays day six.
    let mut seen = Vec::new();
    let dates = stream(&trace, |end, run| {
        seen.push((end, run.map(Run::rows)));
        true
    })
    .unwrap();
    let a = 2u64 << 32;
    let b = 6u64 << 32;
    assert_eq!(
        seen,
        [
            (2, None),
            (4, Some(a..a + 3)),
            (6, None),
            (7, Some(b..b + 3))
        ]
    );
    let mut expected = [EMPTY; 160];
    expected[..3].fill(10);
    assert_eq!(dates, expected);

    let ends = [2, 4, 6, 7];
    for (i, &stop) in ends.iter().enumerate() {
        let mut cuts = Vec::new();
        let result = stream(&trace, |end, _| {
            cuts.push(end);
            end != stop
        });
        assert!(matches!(result, Err(Refused::Abort)));
        assert_eq!(cuts, &ends[..=i]);
    }

    // A full roster and jump == period allow one whole run per cut.
    verify::<1280, 0>(&Trace {
        initial: [0; 1280],
        period: 7,
        days: 15,
        jump: 7,
        remove: None,
    });

    // High-bit day, one live lane and the last admissible horizon in four cuts.
    let p = (1u32 << 30) - 1;
    let mut late = Trace {
        initial: [EMPTY; 160],
        days: EMPTY - p - 1,
        period: p,
        jump: p,
        remove: None,
    };
    late.initial[0] = late.days - 1;
    let key = u64::from(late.initial[0]) << 32;
    let mut paid = Vec::new();
    let dates = stream(&late, |end, run| {
        if let Some(run) = run {
            paid.push((end, run.rows()));
        }
        true
    })
    .unwrap();
    assert_eq!(paid, [(late.days, key..key + 1)]);
    assert_eq!(dates[0], EMPTY - 2);

    let refuse = |t: &Trace<160>| {
        assert!(matches!(
            stream(t, |_, _| panic!("published before eligibility")),
            Err(Refused::Ineligible)
        ));
    };
    refuse(&Trace {
        remove: Some(0),
        ..trace
    });
    refuse(&Trace { jump: 5, ..trace });
    refuse(&Trace {
        initial: [EMPTY; 160],
        ..trace
    });
    // A valid staggered Guard schedule still needs ordinary pair staging.
    let mut staggered = Trace { ..trace };
    staggered.initial[..4].copy_from_slice(&[0, 1, 2, 3]);
    refuse(&staggered);
    let too_many = Trace {
        initial: [0; 1281],
        days: 1,
        period: 1,
        jump: 1,
        remove: None,
    };
    assert!(matches!(
        stream(&too_many, |_, _| panic!("published oversized roster")),
        Err(Refused::Ineligible)
    ));
    for (slot, date) in [(0, EMPTY), (1, EMPTY), (1, 3), (159, 2)] {
        let mut invalid = Trace { ..trace };
        invalid.initial[slot] = date;
        refuse(&invalid);
    }

    for (days, period, jump) in [(0, 4, 2), (7, 0, 2), (7, 4, 0), (EMPTY - 4, 4, 2)] {
        let invalid = Trace {
            days,
            period,
            jump,
            ..trace
        };
        let mut calls = 0;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            stream(&invalid, |_, _| {
                calls += 1;
                false
            })
        }));
        assert!(result.is_err());
        assert_eq!(calls, 0);
    }
}
