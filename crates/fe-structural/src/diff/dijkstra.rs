// Adapted from difftastic (https://github.com/Wilfred/difftastic) at commit
// 73772cae1be347af12d8628220679253bab589d8, files src/diff/shortest_path.rs
// and src/diff/graph.rs (`populate_change_map`). Copyright (c) 2021-2025
// Wilfred Hughes. Licensed under the MIT License (see THIRD_PARTY.md).
//
// Modified for fastedit: std's `BinaryHeap` for the radix heap, vertices
// and predecessors in a `Vec` arena, the out-of-time closure asked as
// vertices are popped, the vertex limit counted across a diff's regions,
// and the route turned into matched and novel byte ranges.

//! Dijkstra's shortest route through a region's graph (`graph.rs`), from
//! both sides' first nodes to both sides' ends, and the matched, novel and
//! replaced ranges along it.

use std::{
    cmp::Reverse,
    collections::{BinaryHeap, hash_map},
    ops::Range,
};

use super::{
    Clock, Fallback, Region, SyntaxDiff, atoms,
    graph::{Edge, Graph, MIN_REPLACED_SIMILARITY, Vertex, WordMap},
};

/// No vertex: the start's predecessor.
const NO_VERTEX: u32 = u32::MAX;

/// A vertex reached, with the cheapest route to it found so far.
struct Reached {
    vertex: Vertex,
    distance: u32,
    /// The vertex before it on that route, and the edge from there.
    predecessor: u32,
    edge: Edge,
    done: bool,
}

/// Diffs `region` into `out`. `vertices` counts the vertices made across
/// the diff's regions; past `max_vertices` the search stops with
/// [`Fallback::GraphLimit`]. The clock is ticked once per vertex popped.
pub(super) fn diff_region(
    sides: &[super::syntax::Lowered; 2],
    texts: [&str; 2],
    region: &Region,
    max_vertices: usize,
    vertices: &mut usize,
    clock: &mut Clock<'_>,
    out: &mut SyntaxDiff,
) -> Result<(), Fallback> {
    let mut graph = Graph::new(sides, texts, region, clock)?;
    let route = shortest_route(&mut graph, max_vertices, vertices, clock)?;
    collect(&graph, &route, clock, out)
}

/// The edges of the cheapest route from the start to the end, each with
/// the vertex it leaves.
fn shortest_route(
    graph: &mut Graph<'_>,
    max_vertices: usize,
    vertices: &mut usize,
    clock: &mut Clock<'_>,
) -> Result<Vec<(Edge, Vertex)>, Fallback> {
    let mut reached: Vec<Reached> = Vec::new();
    let mut index: WordMap<Vertex, u32> = WordMap::default();
    let mut heap: BinaryHeap<Reverse<(u32, u32)>> = BinaryHeap::new();
    let made = |count: &mut usize| -> Result<(), Fallback> {
        *count += 1;
        if *count > max_vertices {
            return Err(Fallback::GraphLimit);
        }
        Ok(())
    };

    let start = graph.start();
    made(vertices)?;
    index.insert(start, 0);
    reached.push(Reached {
        vertex: start,
        distance: 0,
        predecessor: NO_VERTEX,
        // Never read: the start has no predecessor.
        edge: Edge::NovelLeft,
        done: false,
    });
    heap.push(Reverse((0, 0)));

    let mut neighbours = Vec::new();
    let end = loop {
        // There is always a route to the end (every node can be novel), so
        // the heap empties only past it.
        let Some(Reverse((distance, at))) = heap.pop() else {
            return Err(Fallback::GraphLimit);
        };
        let current = &mut reached[at as usize];
        if current.done || distance > current.distance {
            continue;
        }
        current.done = true;
        let vertex = current.vertex;
        clock.tick(1)?;
        if Graph::is_end(vertex) {
            break at;
        }
        neighbours.clear();
        graph.neighbours(vertex, clock, &mut neighbours)?;
        for &(edge, next) in &neighbours {
            let to_next = distance + edge.cost();
            let next_at = match index.entry(next) {
                hash_map::Entry::Occupied(entry) => *entry.get(),
                hash_map::Entry::Vacant(entry) => {
                    made(vertices)?;
                    let next_at = reached.len() as u32;
                    reached.push(Reached {
                        vertex: next,
                        distance: u32::MAX,
                        predecessor: NO_VERTEX,
                        edge,
                        done: false,
                    });
                    *entry.insert(next_at)
                }
            };
            let next_reached = &mut reached[next_at as usize];
            if to_next < next_reached.distance {
                next_reached.distance = to_next;
                next_reached.predecessor = at;
                next_reached.edge = edge;
                heap.push(Reverse((to_next, next_at)));
            }
        }
    };

    let mut route = Vec::new();
    let mut at = end;
    while reached[at as usize].predecessor != NO_VERTEX {
        clock.tick(1)?;
        let Reached {
            edge, predecessor, ..
        } = reached[at as usize];
        route.push((edge, reached[predecessor as usize].vertex));
        at = predecessor;
    }
    route.reverse();
    Ok(route)
}

/// The route's matched, novel and replaced ranges, into `out`.
fn collect(
    graph: &Graph<'_>,
    route: &[(Edge, Vertex)],
    clock: &mut Clock<'_>,
    out: &mut SyntaxDiff,
) -> Result<(), Fallback> {
    let [left_tree, right_tree] = &graph.trees;
    let mut scratch: [Vec<Range<usize>>; 2] = Default::default();
    for &(edge, from) in route {
        let (left, right) = (from.left, from.right);
        match edge {
            Edge::Unchanged { .. } => {
                let [l, r] = &mut scratch;
                l.clear();
                r.clear();
                atoms(left_tree.lowered, left_tree.id(left), l, clock)?;
                atoms(right_tree.lowered, right_tree.id(right), r, clock)?;
                let common = l.len().min(r.len());
                out.matched.extend(l.drain(..common).zip(r.drain(..common)));
                // Only on a hash collision.
                out.novel[0].append(l);
                out.novel[1].append(r);
            }
            Edge::EnterUnchanged { .. } => {
                let pairs = left_tree
                    .delimiter_ranges(left)
                    .into_iter()
                    .zip(right_tree.delimiter_ranges(right));
                for pair in pairs {
                    match pair {
                        (Some(l), Some(r)) => out.matched.push((l, r)),
                        (l, r) => {
                            out.novel[0].extend(l);
                            out.novel[1].extend(r);
                        }
                    }
                }
            }
            Edge::ReplacedComment { similarity } => {
                let (Some(l), Some(r)) = (left_tree.atom(left), right_tree.atom(right)) else {
                    unreachable!("comments are atoms");
                };
                out.novel[0].push(l.clone());
                out.novel[1].push(r.clone());
                if similarity >= MIN_REPLACED_SIMILARITY {
                    out.replaced.push((l, r));
                }
            }
            Edge::NovelLeft => out.novel[0].extend(left_tree.atom(left)),
            Edge::NovelRight => out.novel[1].extend(right_tree.atom(right)),
            Edge::EnterNovelLeft => {
                out.novel[0].extend(left_tree.delimiter_ranges(left).into_iter().flatten())
            }
            Edge::EnterNovelRight => {
                out.novel[1].extend(right_tree.delimiter_ranges(right).into_iter().flatten())
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::{Limits, syntax};

    fn lowered(text: &str) -> syntax::Lowered {
        let rust = fe_syntax::language_by_name("rust").unwrap();
        let tree = fe_syntax::parse_str(rust, text, || false).unwrap();
        syntax::lower(rust, &tree, text, &Limits::default(), &mut || false).unwrap()
    }

    /// The root's children on each side as one region.
    fn whole(sides: &[syntax::Lowered; 2]) -> Region {
        let top = |side: &syntax::Lowered| match &side.nodes[side.root].shape {
            syntax::Shape::List { children, .. } => children.clone(),
            syntax::Shape::Atom { .. } => unreachable!("the root is a list"),
        };
        Region {
            left: top(&sides[0]),
            right: top(&sides[1]),
        }
    }

    fn functions(count: usize, name: &str) -> String {
        let body: String = (0..count)
            .map(|i| format!("    let {name}{i} = {i} + {name};\n"))
            .collect();
        format!("fn f() {{\n{body}}}\n")
    }

    #[test]
    fn the_search_stops_at_the_vertex_limit() {
        let (left, right) = (functions(10, "a"), functions(10, "b"));
        let sides = [lowered(&left), lowered(&right)];
        let region = whole(&sides);
        let run = |max_vertices: usize| {
            let mut never = || false;
            let mut clock = Clock::new(&mut never);
            let mut vertices = 0;
            let result = diff_region(
                &sides,
                [&left, &right],
                &region,
                max_vertices,
                &mut vertices,
                &mut clock,
                &mut SyntaxDiff::default(),
            );
            (result, vertices)
        };
        let (result, made) = run(usize::MAX);
        result.unwrap();
        assert!(made > 50, "{made}");
        assert_eq!(run(made).0, Ok(()));
        assert_eq!(run(made - 1).0, Err(Fallback::GraphLimit));
        assert_eq!(run(50).0, Err(Fallback::GraphLimit));
    }

    #[test]
    fn the_search_asks_the_clock_as_it_pops() {
        let (left, right) = (functions(20, "a"), functions(20, "b"));
        let sides = [lowered(&left), lowered(&right)];
        let region = whole(&sides);
        let run = |stop_at: usize| {
            let mut asks = 0;
            let mut count = || {
                asks += 1;
                asks >= stop_at
            };
            let mut clock = Clock::new(&mut count);
            let result = diff_region(
                &sides,
                [&left, &right],
                &region,
                usize::MAX,
                &mut 0,
                &mut clock,
                &mut SyntaxDiff::default(),
            );
            (result, asks)
        };
        let (result, asks) = run(usize::MAX);
        result.unwrap();
        assert!(asks > 2, "{asks}");
        for stop_at in [1, asks / 2, asks] {
            assert_eq!(run(stop_at).0, Err(Fallback::OutOfTime), "{stop_at}");
        }
    }
}
