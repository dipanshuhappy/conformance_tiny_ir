//! Shared by the test files: verdict readers and the real traces.
#![allow(dead_code)]

use serum_numeric::ghosts::fold_trace;
use serum_numeric::world::{Params, Side, Step, Trader, World};
use tiny_ir::{eval_schema, CheckReport, FindingKind, Schema, ValueCtx};

/// Tiny's three answers for one schema on one photo.
#[derive(Debug, PartialEq, Eq)]
pub struct Verdict {
    pub fails: Vec<String>,
    pub undecided: Vec<String>,
}

impl Verdict {
    pub fn pass(&self) -> bool {
        self.fails.is_empty() && self.undecided.is_empty()
    }
}

pub fn judge(label: &str, schema: &Schema, ctx: &ValueCtx) -> Verdict {
    let report: CheckReport = eval_schema(schema, ctx, None);
    for f in &report.findings {
        eprintln!("[{label}] {:?} {}: {}", f.kind, f.field, f.message);
    }
    let pick = |k: FindingKind| {
        let mut v: Vec<String> = report
            .findings
            .iter()
            .filter(|f| f.kind == k)
            .map(|f| f.field.clone())
            .collect();
        v.dedup();
        v
    };
    Verdict {
        fails: pick(FindingKind::Fail),
        undecided: pick(FindingKind::Undecidable),
    }
}

pub const PASS: Verdict = Verdict {
    fails: vec![],
    undecided: vec![],
};

pub fn fail(fields: &[&str]) -> Verdict {
    Verdict {
        fails: fields.iter().map(|s| s.to_string()).collect(),
        undecided: vec![],
    }
}

pub fn open(fields: &[&str]) -> Verdict {
    Verdict {
        fails: vec![],
        undecided: fields.iter().map(|s| s.to_string()).collect(),
    }
}

/// A ghost's number, as the photo holds it. `None`: not a Known number.
pub fn num(ctx: &ValueCtx, key: &str) -> Option<f64> {
    match ctx.read(key) {
        tiny_ir::Slot::Present(tiny_ir::Partial::Scalar(tiny_ir::Atom::Num(n))) => Some(*n),
        _ => None,
    }
}

/// Overwrite one `u64` word of a byte image: a planted local fixture.
pub fn plant(bytes: &mut [u8], at: usize, value: u64) {
    bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

/// A real trace: the steps the ELF ran, and one photo per step.
pub struct Trace {
    pub world: World,
    pub maker: Trader,
    pub taker: Trader,
    pub steps: Vec<Step>,
    pub photos: Vec<ValueCtx>,
}

impl Trace {
    /// The index of every step whose label starts with `prefix`.
    pub fn at(&self, prefix: &str) -> Vec<usize> {
        self.steps
            .iter()
            .enumerate()
            .filter(|(_, s)| s.label.starts_with(prefix))
            .map(|(i, _)| i)
            .collect()
    }
}

pub const AVG_THRESHOLD: u64 = 50;

/// coin lot 100, pc lot 10. Maker asks 300 lots at 100; the taker bids
/// 100 lots at 100 (one big fill), then `small` bids of 1 lot at 100,
/// each matched on its own; then events are consumed and both settle.
pub fn small_fills_trace(fee_rate_bps: u16, small: usize) -> Trace {
    let mut world = World::new(Params {
        coin_lot_size: 100,
        pc_lot_size: 10,
        fee_rate_bps,
        pc_dust_threshold: 100,
    });
    let maker = world.trader(1_000_000, 0);
    let taker = world.trader(0, 10_000_000);
    let mut steps = vec![];
    steps.push(world.step("new_order ask", |w| {
        w.new_order(&maker, Side::Ask, 100, 300)
    }));
    steps.push(world.step("new_order bid big", |w| {
        w.new_order(&taker, Side::Bid, 100, 100)
    }));
    steps.push(world.step("match big", |w| w.match_orders(16)));
    for i in 0..small {
        steps.push(world.step(&format!("new_order bid small {i}"), |w| {
            w.new_order(&taker, Side::Bid, 100, 1)
        }));
        steps.push(world.step(&format!("match small {i}"), |w| w.match_orders(16)));
    }
    steps.push(world.step("consume", |w| w.consume_events(&[&maker, &taker], 64)));
    steps.push(world.step("settle maker", |w| w.settle(&maker)));
    steps.push(world.step("settle taker", |w| w.settle(&taker)));
    assert!(steps.iter().all(|s| s.ok), "every step of this trace runs");
    let photos = fold_trace(&steps, AVG_THRESHOLD).expect("part names");
    Trace {
        world,
        maker,
        taker,
        steps,
        photos,
    }
}

/// 2^20 lots at a price of 2^40 pc lots, both lot sizes 1: one trade whose
/// notional is 2^60 — far over 2^53, well inside u64.
pub const BIG_QTY: u64 = 1 << 20;
pub const BIG_PRICE: u64 = 1 << 40;

pub fn big_notional_trace() -> Trace {
    let mut world = World::new(Params {
        coin_lot_size: 1,
        pc_lot_size: 1,
        fee_rate_bps: 22,
        pc_dust_threshold: 100,
    });
    let maker = world.trader(BIG_QTY, 0);
    let taker = world.trader(0, 1 << 62);
    let steps = vec![
        world.step("new_order ask", |w| {
            w.new_order(&maker, Side::Ask, BIG_PRICE, BIG_QTY)
        }),
        world.step("new_order bid", |w| {
            w.new_order(&taker, Side::Bid, BIG_PRICE, BIG_QTY)
        }),
        world.step("match", |w| w.match_orders(16)),
        world.step("consume", |w| w.consume_events(&[&maker, &taker], 64)),
        world.step("settle maker", |w| w.settle(&maker)),
        world.step("settle taker", |w| w.settle(&taker)),
    ];
    assert!(steps.iter().all(|s| s.ok), "every step of this trace runs");
    let photos = fold_trace(&steps, AVG_THRESHOLD).expect("part names");
    Trace {
        world,
        maker,
        taker,
        steps,
        photos,
    }
}
