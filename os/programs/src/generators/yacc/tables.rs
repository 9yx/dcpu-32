//! LR(0) item sets with merged lookaheads propagated to a fixed point.
use super::*;

type Item = (usize, usize); // production number, dot
type State = BTreeMap<Item, u64>;
type Edges<'a> = BTreeMap<&'a str, usize>;

fn closure(g: &Grammar, mut state: State) -> State {
    loop {
        let count = state.len();
        for (r, dot) in state.keys().copied().collect::<Vec<_>>() {
            if let Some(name) = g.rules[r].right.get(dot) {
                for (i, p) in g.rules.iter().enumerate() {
                    if p.left == *name {
                        state.entry((i, 0)).or_default();
                    }
                }
            }
        }
        if state.len() == count {
            return state;
        }
    }
}

fn automaton<'a>(g: &Grammar<'a>) -> Result<(Vec<State>, Vec<Edges<'a>>)> {
    let mut states = vec![closure(g, BTreeMap::from([((0, 0), 0)]))];
    let mut edges = vec![];
    let mut items = states[0].len();
    while edges.len() < states.len() {
        let mut moves = BTreeMap::<_, State>::new();
        for &(r, dot) in states[edges.len()].keys() {
            if let Some(&symbol) = g.rules[r].right.get(dot) {
                moves.entry(symbol).or_default().insert((r, dot + 1), 0);
            }
        }
        let mut row = Edges::new();
        for (symbol, kernel) in moves {
            let next = closure(g, kernel);
            let dest = if let Some(i) = states.iter().position(|v| *v == next) {
                i
            } else {
                items += next.len();
                if items > 4096 || states.len() >= 256 {
                    return Err(LIMIT);
                }
                states.push(next);
                states.len() - 1
            };
            row.insert(symbol, dest);
        }
        edges.push(row);
    }
    Ok((states, edges))
}

fn first_of(
    seq: &[&str],
    first: &BTreeMap<&str, u64>,
    nullable: &BTreeSet<&str>,
    follow: u64,
) -> u64 {
    let mut bits = 0;
    for name in seq {
        bits |= first[name];
        if !nullable.contains(name) {
            return bits;
        }
    }
    bits | follow
}
fn add(place: &mut u64, bits: u64) -> bool {
    let old = *place;
    *place |= bits;
    old != *place
}
fn lookaheads(g: &Grammar, states: &mut [State], edges: &[Edges]) {
    let mut first = BTreeMap::new();
    let mut nullable = BTreeSet::new();
    for (i, &name) in g.tokens.keys().enumerate() {
        first.insert(name, 1u64 << i);
    }
    for rule in &g.rules {
        first.insert(rule.left, 0);
    }
    loop {
        let mut changed = false;
        for rule in &g.rules {
            let bits = first_of(&rule.right, &first, &nullable, 0);
            changed |= add(first.get_mut(rule.left).unwrap(), bits);
            if rule.right.iter().all(|n| nullable.contains(n)) {
                changed |= nullable.insert(rule.left);
            }
        }
        if !changed {
            break;
        }
    }
    states[0].insert((0, 0), first["$end"]);
    loop {
        let mut changed = false;
        for i in 0..states.len() {
            let items: Vec<_> = states[i]
                .iter()
                .map(|(&item, &bits)| (item, bits))
                .collect();
            for ((r, dot), bits) in items {
                if bits == 0 {
                    continue;
                }
                let rhs = &g.rules[r].right;
                let Some(&symbol) = rhs.get(dot) else {
                    continue;
                };
                let dest = edges[i][symbol];
                changed |= add(states[dest].get_mut(&(r, dot + 1)).unwrap(), bits);
                if g.tokens.contains_key(symbol) {
                    continue;
                }
                let next = first_of(&rhs[dot + 1..], &first, &nullable, bits);
                for (&(p, d), target) in &mut states[i] {
                    if d == 0 && g.rules[p].left == symbol {
                        changed |= add(target, next);
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
}

// Positive actions shift to a state, negative actions reduce, zero rejects.
fn resolve(g: &Grammar, token: &str, old: i32, r: usize) -> i32 {
    if old <= 0 {
        return old;
    } // earlier reduction wins
    let reduce = -(r as i32);
    match (g.rules[r].prec, g.precedence.get(token)) {
        (Some((a, _)), Some(&(b, assoc))) if a == b => match assoc {
            Assoc::Left => reduce,
            Assoc::Right => old,
            Assoc::Non => 0,
        },
        (Some((a, _)), Some(&(b, _))) if a > b => reduce,
        _ => old,
    }
}

pub(super) fn build(g: &Grammar) -> Result<(String, String)> {
    let (mut states, edges) = automaton(g)?;
    lookaheads(g, &mut states, &edges);
    let mut code =
        String::from("static const struct { int state, symbol, action; } yytable[] = {\n");
    let mut report = String::new();
    let mut symbols = g.tokens.clone();
    for (i, p) in g.rules.iter().enumerate() {
        symbols.entry(p.left).or_insert(-1 - i as i32);
        writeln!(report, "{i} {} : {}", p.left, p.right.join(" ")).unwrap();
    }
    for (i, state) in states.iter().enumerate() {
        writeln!(report, "\nstate {i}").unwrap();
        let mut row: BTreeMap<_, _> = edges[i].iter().map(|(&s, &v)| (s, v as i32)).collect();
        for (&(r, dot), &bits) in state {
            if dot != g.rules[r].right.len() {
                continue;
            }
            for (k, &token) in g.tokens.keys().enumerate() {
                if bits & (1u64 << k) == 0 {
                    continue;
                }
                let action = if r == 0 {
                    32767
                } else if let Some(&old) = row.get(token) {
                    writeln!(report, " conflict on {token}, rule {r}").unwrap();
                    resolve(g, token, old, r)
                } else {
                    -(r as i32)
                };
                row.insert(token, action);
            }
        }
        for (token, op) in row {
            writeln!(code, "{{{i},{},{op}}},", symbols[token]).unwrap();
            writeln!(report, " {token} {op}").unwrap();
        }
        if code.len() + report.len() > 98304 {
            return Err(LIMIT);
        }
    }
    code.push_str("};\nstatic const struct { int lhs, len; } yyrules[] = {\n");
    for r in &g.rules {
        writeln!(code, "{{{},{}}},", symbols[r.left], r.right.len()).unwrap();
    }
    code.push_str("};\n");
    Ok((code, report))
}
