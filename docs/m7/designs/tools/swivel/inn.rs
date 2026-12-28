//! A moving knob passes the resident during the speech hold. The plan has
//! no access to a live receipt or future choice. Every branch returns to
//! the original elbow at rest before the released decision at tick 126.
use crate::episode::{Frame, Ledger, Receipt, Stage};
use crate::math::{V, Y};
use crate::scene::{sample, schedule, Route, Sample, DEN, KG, LAST};
use crate::solve::*;

pub const START: i32 = 102;
pub const N: usize = 23;
pub const BALL: f64 = 0.017;
const RADII: [f64; 3] = [0.043, 0.043, 0.038];
pub const ROUTES: [Route; 3] = [Route::Direct, Route::Table, Route::Cancel];
pub const POSITIVE: u64 = !0 << 32;
pub type Path = [State; N + 1];

pub struct Inn {
    pub s: V,
    pub neutral: V,
    pub wrist: V,
    pub u: V,
    pub v: V,
    pub n: V,
    hand: V,
    cup: V,
    model: Model,
    drive: Drive,
    d: f64,
}
impl Inn {
    pub fn bind() -> Self {
        let initial = sample(START, Route::Direct).unwrap();
        let j = initial.actors[1].joint;
        let (s, neutral, wrist, hand) = (j[7], j[8], j[9], j[10]);
        let cup = initial.cup.p;
        let d = (wrist - s).norm();
        let n = (wrist - s) / d;
        let u = (neutral - s - n * n.dot(neutral - s)).unit();
        let v = n.cross(u);
        let local = |a: V| [u.dot(a), v.dot(a), n.dot(a)];
        let model = Arm {
            a: 0.32,
            b: 0.27,
            d,
            radii: RADII,
            m: [1.7, 1.2],
            midpoint_mass: true,
            limit: [29.999, 14.999],
        }
        .bind()
        .unwrap();
        let gravity = -Y * 9.81;
        let reaction =
            gravity * (KG * schedule(START, Route::Direct).shares[1] as f64 / DEN as f64);
        let palm = gravity * 0.45;
        let drive = Drive {
            g: local(gravity),
            f: local(reaction + palm),
            moment: local((cup - wrist).cross(reaction) + (hand - wrist).cross(palm)),
        };
        Self {
            s,
            neutral,
            wrist,
            hand,
            cup,
            u,
            v,
            n,
            d,
            model,
            drive,
        }
    }

    pub fn elbow(&self, (cos, sin): (f64, f64)) -> V {
        let [h, r] = self.model.shape();
        self.s + self.n * h + (self.u * cos + self.v * sin) * r
    }

    // Affine between *integer* knots, including a one-edge pause at the turn.
    fn knob(&self, i: usize) -> Vec3 {
        let [h, r] = self.model.shape();
        [
            0.75 * r + (i as f64 - 11.5).abs() * 0.013,
            -0.035,
            self.d + 0.75 * (h - self.d),
        ]
    }
    pub fn ball(&self, i: usize) -> V {
        let [x, y, z] = self.knob(i);
        self.s + self.u * x + self.v * y + self.n * z
    }
    pub fn edges<const SEARCH: bool, const REUSE: bool>(&self) -> [Edges; N] {
        self.mapped_edges::<SEARCH, REUSE>(|b| b)
    }
    pub fn mapped_edges<const SEARCH: bool, const REUSE: bool>(
        &self,
        mut map: impl FnMut(Ball) -> Ball,
    ) -> [Edges; N] {
        let mut compiler = self.model.compiler();
        std::array::from_fn(|i| {
            compiler
                .compile::<SEARCH, REUSE>(&Tick {
                    load: [self.drive; 2],
                    obstacles: &[map(Ball {
                        a: self.knob(i),
                        b: self.knob(i + 1),
                        radius: BALL,
                    })],
                    legal_cells: POSITIVE,
                })
                .unwrap()
        })
    }

    fn project(&self, t: i32, route: Route, path: &Path) -> Sample {
        let mut now = sample(t, route).unwrap();
        if let Some(state) = path.get((t - START) as usize) {
            let j = &mut now.actors[1].joint;
            assert_eq!(
                [j[7], j[8], j[9], j[10], now.cup.p],
                [self.s, self.neutral, self.wrist, self.hand, self.cup]
            );
            assert_eq!(
                schedule(t, route).shares,
                schedule(START, Route::Direct).shares
            );
            let p = self.elbow(state.pole());
            if state.angle() == 0 {
                assert!((p - self.neutral).norm() < 1e-12)
            } else {
                j[8] = p;
            }
        }
        now
    }

    // The wet binding is independent. Start the cancellable take on dry
    // authority, then consume the actual released choice at tick 126.
    fn initial(route: Route) -> Route {
        if route == Route::Cancel {
            Route::Direct
        } else {
            route
        }
    }

    pub fn play(
        &self,
        route: Route,
        path: Option<&Path>,
        mut output: impl FnMut(Receipt, Stage, Frame),
    ) {
        let start = Self::initial(route);
        let mut book = Ledger::new(start);
        let mut stage = Stage::bind(start).unwrap();
        for tick in 0..=LAST {
            let receipt = book
                .confirm(if tick < 126 { start } else { route })
                .unwrap();
            stage.refresh(receipt.live).unwrap();
            if let Some(choice) = receipt.decision {
                stage.route = choice;
            }
            let t = i32::from(tick);
            let samples = [t - 1, t, t + 1].map(|k| match path {
                Some(p) => self.project(k, stage.route, p),
                None => sample(k, stage.route).unwrap(),
            });
            // draft rechecks the selected binding and tick, both sockets,
            // calibrated geometry, all loads, joint moments and pressures.
            let (next, row) = stage.draft(receipt, samples).unwrap();
            output(receipt, next, row);
            stage = next;
        }
    }

    pub fn replay(&self, route: Route, path: &Path, mut emit: impl FnMut(&Frame)) -> [usize; 3] {
        let mut reference = Stage::bind(Self::initial(route)).unwrap();
        let mut stats = [0; 3];
        self.play(route, Some(path), |receipt, next, row| {
            let mut baseline = reference.advance(receipt).unwrap();
            assert_eq!(next, reference);
            let t = i32::from(receipt.tick);

            // Whitelist the changed values. The grip sites, other actor, all
            // sites' geometry, D4 loads and every controller output stay equal.
            stats[0] += 1;
            if (START..=START + N as i32).contains(&t) {
                stats[1] += usize::from(row.pose != baseline.pose);
                baseline.pose.actors[1].joint[8] = row.pose.actors[1].joint[8];
                let feet = 8..16;
                assert!(row.field.problem.sites[feet.clone()]
                    .iter()
                    .map(|site| site.id)
                    .eq(9..=16));
                let changes = row.field.field[feet.clone()] != baseline.field.field[feet.clone()];
                stats[2] += usize::from(changes);
                if changes {
                    // Even the neighboring acceleration knots need new support.
                    // The original pressure witness fails the edited demand.
                    assert!(row.field.problem.verify(&baseline.field.field).is_err());
                    // An old Candidate includes the old inertial demands.
                    // Rebind just the proposed force rows to this exact clip.
                    let clip = [t - 1, t, t + 1].map(|k| self.project(k, next.route, path));
                    let check = |rows| {
                        crate::dynamics::verify_witness(
                            next.route,
                            receipt.tick,
                            &clip,
                            receipt.live.binding.mu,
                            rows,
                            &crate::dynamics::LIMITS,
                        )
                    };
                    assert_eq!(check(&row.field.field), Ok((row.proof, row.joint)));
                    assert!(check(&baseline.field.field).is_err());
                    baseline.field.problem.bodies[1] = row.field.problem.bodies[1];
                    baseline.field.field[feet.clone()].copy_from_slice(&row.field.field[feet]);
                    for k in [3, 4, 6, 7, 8, 9, 10, 11] {
                        baseline.joint[1][k] = row.joint[1][k]
                    }
                    baseline.proof = row.proof;
                }
                emit(&row)
            }
            assert_eq!(row, baseline);
        });
        stats
    }

    pub fn trace(&self, path: &Path, blocked: i32, changes: usize) {
        print!(
            concat!(
                "{{\"schema\":\"sapphire.swivel.v1\",\"hz\":60,\"blocked\":{},\"changes\":{},",
                "\"shoulder\":{:?},\"neutral\":{:?},\"wrist\":{:?},\"hand\":{:?},\"cup\":{:?},",
                "\"radii_m\":{:?},\"ball_radius_m\":{},\"knots\":["
            ),
            blocked,
            changes,
            self.s.array(),
            self.neutral.array(),
            self.wrist.array(),
            self.hand.array(),
            self.cup.array(),
            RADII,
            BALL
        );
        self.replay(Route::Direct, path, |row| {
            let i = (i32::from(row.tick) - START) as usize;
            if i != 0 {
                print!(",")
            }
            print!(
                concat!(
                    "{{\"tick\":{},\"angle_deg\":{},\"speed_dps\":{},",
                    "\"ball\":{:?},\"elbow\":{:?},\"shoulder_Nm\":{},\"elbow_Nm\":{}}}"
                ),
                row.tick,
                path[i].angle(),
                path[i].speed() * 120,
                self.ball(i).array(),
                row.pose.actors[1].joint[8].array(),
                row.joint[1][3].norm(),
                row.joint[1][4].norm()
            );
        });
        println!("]}}")
    }

    pub fn audit(&self, path: &Path) {
        for route in ROUTES {
            self.replay(route, path, |row| {
                let b = row.field.problem.bodies[1];
                println!(
                    concat!(
                        "{{\"route\":\"{:?}\",\"tick\":{},\"c_nm\":{:?},\"force_un\":{:?},",
                        "\"torque_fnm\":{:?},\"sole_un\":{:?},\"joint_Nm\":{:?},",
                        "\"elbow\":{:?},\"com\":{:?}}}"
                    ),
                    route,
                    row.tick,
                    b.c,
                    b.force,
                    b.moment,
                    &row.field.field[8..16],
                    row.joint[1].map(V::array),
                    row.pose.actors[1].joint[8].array(),
                    row.pose.actors[1].center().array()
                );
            });
        }
    }
}

pub fn propose(edges: &[Edges; N]) -> Result<(Path, usize), Error> {
    let mut history = [Budget::default(); N + 1];
    let mut path = [HOME; N + 1];
    let changes = plan(edges, HOME, Budget::rest(0)?, &mut history, &mut path)?;
    Ok((path, changes))
}

pub fn greedy(edges: &[Edges; N]) -> Option<i32> {
    let mut current = HOME;
    for (i, edge) in edges.iter().enumerate() {
        let Some(next) = edge.step(current, None) else {
            return Some(START + i as i32);
        };
        current = next
    }
    None
}
