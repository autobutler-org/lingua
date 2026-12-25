use super::*;

fn step(def: Option<VReg>, reads: &[VReg]) -> Step {
    Step {
        reads: reads.to_vec(),
        def,
        call: false,
    }
}

fn call(def: Option<VReg>, reads: &[VReg]) -> Step {
    Step {
        call: true,
        ..step(def, reads)
    }
}

fn block(steps: Vec<Step>, targets: &[BlockId]) -> Steps {
    Steps {
        steps,
        targets: targets.to_vec(),
    }
}

#[test]
fn a_result_takes_the_register_of_the_operand_that_dies_there() {
    // v1 = f(v0); v2 = f(v1); ret v2
    let blocks = [block(
        vec![step(Some(1), &[0]), step(Some(2), &[1]), step(None, &[2])],
        &[],
    )];
    assert_eq!(
        allocate(&blocks, 1, 4, &[3, 6]),
        Allocation {
            // Nothing mentions v3
            homes: vec![
                Some(Home::Reg(3)),
                Some(Home::Reg(3)),
                Some(Home::Reg(3)),
                None
            ],
            slots: 0,
            entry: vec![0],
        }
    );
}

#[test]
fn a_register_read_after_a_loop_is_not_reused_inside_it() {
    // b0: v0, v1 = ...; b1: branch v1; b2: v2 = ...; v1 = f(v2); jump b1; b3: ret v0
    let blocks = [
        block(
            vec![step(Some(0), &[]), step(Some(1), &[]), step(None, &[])],
            &[1],
        ),
        block(vec![step(None, &[1])], &[2, 3]),
        block(
            vec![step(Some(2), &[]), step(Some(1), &[2]), step(None, &[])],
            &[1],
        ),
        block(vec![step(None, &[0])], &[]),
    ];
    let homes = allocate(&blocks, 0, 3, &[3, 6, 7]).homes;
    assert_eq!(homes[0], Some(Home::Reg(3)));
    assert_eq!(homes[1], Some(Home::Reg(6)));
    assert_ne!(homes[2], homes[0]);

    // v0 is only read at the top of the loop, and lives around the back edge all the same
    let blocks = [
        block(vec![step(Some(0), &[]), step(None, &[])], &[1]),
        block(vec![step(None, &[0])], &[2, 3]),
        block(
            vec![step(Some(1), &[]), step(None, &[1]), step(None, &[])],
            &[1],
        ),
        block(vec![step(None, &[])], &[]),
    ];
    let homes = allocate(&blocks, 0, 2, &[3, 6]).homes;
    assert_eq!(homes, [Some(Home::Reg(3)), Some(Home::Reg(6))]);
}

#[test]
fn only_what_is_live_across_a_call_goes_to_the_frame() {
    // v2 = ...; v3 = call(v0, v2); v4 = f(v3, v1); ret v4
    let blocks = [block(
        vec![
            step(Some(2), &[]),
            call(Some(3), &[0, 2]),
            step(Some(4), &[3, 1]),
            step(None, &[4]),
        ],
        &[],
    )];
    let allocation = allocate(&blocks, 2, 5, &[3, 6]);
    assert_eq!(
        allocation.homes,
        [
            Some(Home::Reg(3)),
            // A parameter keeps the slot it came in
            Some(Home::Param),
            Some(Home::Reg(6)),
            Some(Home::Reg(3)),
            Some(Home::Reg(3)),
        ]
    );
    assert_eq!((allocation.slots, allocation.entry), (0, vec![0]));

    // A call on a path that never comes back does not count
    let blocks = [
        block(vec![step(Some(0), &[]), step(None, &[0])], &[1, 2]),
        block(vec![call(None, &[]), step(None, &[])], &[]),
        block(vec![step(None, &[0])], &[]),
    ];
    assert_eq!(allocate(&blocks, 0, 1, &[3]).homes, [Some(Home::Reg(3))]);
}

#[test]
fn the_interval_that_ends_last_is_spilled_and_slots_are_shared() {
    // v0 lives longest; v1 and v2 fit the one register in turn
    let blocks = [block(
        vec![
            step(Some(0), &[]),
            step(Some(1), &[]),
            step(None, &[1]),
            step(Some(2), &[]),
            step(None, &[2]),
            step(None, &[0]),
        ],
        &[],
    )];
    let allocation = allocate(&blocks, 0, 3, &[3]);
    assert_eq!(
        allocation.homes,
        [Some(Home::Slot(0)), Some(Home::Reg(3)), Some(Home::Reg(3))]
    );
    assert_eq!(allocation.slots, 1);

    // Two values, each live across its own call, one after the other
    let blocks = [block(
        vec![
            step(Some(0), &[]),
            call(None, &[]),
            step(None, &[0]),
            step(Some(1), &[]),
            call(None, &[]),
            step(None, &[1]),
        ],
        &[],
    )];
    let allocation = allocate(&blocks, 0, 2, &[3]);
    assert_eq!(allocation.homes, [Some(Home::Slot(0)); 2]);
    assert_eq!(allocation.slots, 1);
}

// xorshift64
fn random(state: &mut u64) -> impl FnMut(u32) -> u32 {
    move |n| {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        u32::try_from(*state % u64::from(n)).unwrap()
    }
}

// Two registers live at once never share a home, and nothing live across a call is in a
// register, on random graphs with loops
#[test]
fn live_registers_never_share_a_home_on_random_graphs() {
    let mut state = 0x9e37_79b9_7f4a_7c15;
    let mut below = random(&mut state);
    for _ in 0..2000 {
        let (params, vregs, blocks) = (below(4), 4 + below(20), 1 + below(8));
        let mut graph = Vec::new();
        for _ in 0..blocks {
            let mut steps = Vec::new();
            for _ in 0..=below(8) {
                steps.push(Step {
                    reads: (0..below(4)).map(|_| below(vregs)).collect(),
                    def: (below(4) > 0).then(|| below(vregs)),
                    call: below(8) == 0,
                });
            }
            steps.push(step(None, &[below(vregs)]));
            let targets = (0..below(3)).map(|_| below(blocks)).collect();
            graph.push(Steps { steps, targets });
        }
        let registers = &[3, 6, 7, 8][..=below(4) as usize];
        let allocation = allocate(&graph, params, vregs, registers);
        // A parameter's own slot is its alone
        let home = |v: VReg| match allocation.homes[v as usize].unwrap() {
            Home::Param => {
                assert!(v < params);
                (Home::Param, v)
            }
            Home::Slot(slot) => {
                assert!(v >= params && slot < allocation.slots);
                (Home::Slot(slot), 0)
            }
            reg @ Home::Reg(_) => (reg, 0),
        };
        let distinct = |live: &Bits| {
            let homes: Vec<_> = members(live).map(home).collect();
            for (i, a) in homes.iter().enumerate() {
                assert!(!homes[..i].contains(a), "{graph:?}\n{allocation:?}");
            }
        };
        let empty = vec![0; 1];
        let live_in = live_in(&graph, &empty);
        for block in &graph {
            let mut live = live_out(block, &live_in, &empty);
            for step in block.steps.iter().rev() {
                // The definition is written while everything live after it holds its value
                if let Some(v) = step.def {
                    set(&mut live, v);
                }
                distinct(&live);
                if let Some(v) = step.def {
                    clear(&mut live, v);
                }
                if step.call {
                    assert!(
                        members(&live).all(|v| !matches!(home(v).0, Home::Reg(_))),
                        "{graph:?}\n{allocation:?}"
                    );
                }
                step_back(&mut live, step);
                distinct(&live);
            }
        }
        for v in members(&live_in[0]).filter(|v| *v < params) {
            let in_register = matches!(home(v).0, Home::Reg(_));
            assert_eq!(allocation.entry.contains(&v), in_register);
        }
    }
}
