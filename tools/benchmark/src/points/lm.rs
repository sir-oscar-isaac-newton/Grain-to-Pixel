//! A small damped least-squares solver (Levenberg-Marquardt) for problems with a few shared
//! numbers and a few numbers of each block (frame). Derivatives are numerical; only the block a
//! local number belongs to is computed again for it.

/// A least-squares problem. The numbers are `globals()` shared ones followed by `locals()` for
/// each block.
pub trait Problem {
    fn globals(&self) -> usize;
    fn locals(&self) -> usize;
    fn blocks(&self) -> usize;
    /// The residuals of one block, appended to `out`.
    fn block(&self, block: usize, global: &[f64], local: &[f64], out: &mut Vec<f64>);
    /// The residuals of the shared numbers alone, appended to `out`.
    fn shared(&self, _global: &[f64], _out: &mut Vec<f64>) {}
}

/// The step of the numerical derivative.
const STEP: f64 = 1e-4;
/// The relative gain below which the search stops.
const TOLERANCE: f64 = 1e-6;

fn local_of<'a>(problem: &impl Problem, x: &'a [f64], block: usize) -> &'a [f64] {
    let (g, l) = (problem.globals(), problem.locals());
    &x[g + block * l..g + (block + 1) * l]
}

fn cost(problem: &impl Problem, x: &[f64]) -> f64 {
    let global = &x[..problem.globals()];
    let mut out = Vec::new();
    problem.shared(global, &mut out);
    let mut sum: f64 = out.iter().map(|r| r * r).sum();
    for block in 0..problem.blocks() {
        out.clear();
        problem.block(block, global, local_of(problem, x, block), &mut out);
        sum += out.iter().map(|r| r * r).sum::<f64>();
    }
    sum
}

/// Adds `J^T J` and `J^T r` of one group of residuals to the normal equations. `index[j]` is the
/// number column `j` of the Jacobian belongs to.
fn accumulate(
    normal: &mut [f64],
    gradient: &mut [f64],
    index: &[usize],
    jacobian: &[Vec<f64>],
    residuals: &[f64],
) {
    let n = gradient.len();
    for (a, column_a) in jacobian.iter().enumerate() {
        gradient[index[a]] += column_a
            .iter()
            .zip(residuals)
            .map(|(j, r)| j * r)
            .sum::<f64>();
        for (b, column_b) in jacobian.iter().enumerate().skip(a) {
            let dot: f64 = column_a.iter().zip(column_b).map(|(p, q)| p * q).sum();
            normal[index[a] * n + index[b]] += dot;
            if a != b {
                normal[index[b] * n + index[a]] += dot;
            }
        }
    }
}

fn normal_equations(problem: &impl Problem, x: &[f64]) -> (Vec<f64>, Vec<f64>) {
    let n = x.len();
    let (g, l) = (problem.globals(), problem.locals());
    let mut normal = vec![0.0; n * n];
    let mut gradient = vec![0.0; n];
    let difference = |moved: Vec<f64>, at: &[f64]| -> Vec<f64> {
        moved.iter().zip(at).map(|(m, a)| (m - a) / STEP).collect()
    };
    let shared = |global: &[f64]| {
        let mut out = Vec::new();
        problem.shared(global, &mut out);
        out
    };
    let global = x[..g].to_vec();
    let at = shared(&global);
    if !at.is_empty() {
        let jacobian: Vec<Vec<f64>> = (0..g)
            .map(|j| {
                let mut moved = global.clone();
                moved[j] += STEP;
                difference(shared(&moved), &at)
            })
            .collect();
        let index: Vec<usize> = (0..g).collect();
        accumulate(&mut normal, &mut gradient, &index, &jacobian, &at);
    }
    for block in 0..problem.blocks() {
        let local = local_of(problem, x, block).to_vec();
        let run = |global: &[f64], local: &[f64]| {
            let mut out = Vec::new();
            problem.block(block, global, local, &mut out);
            out
        };
        let at = run(&global, &local);
        let mut jacobian = Vec::with_capacity(g + l);
        let mut index = Vec::with_capacity(g + l);
        for j in 0..g {
            let mut moved = global.clone();
            moved[j] += STEP;
            jacobian.push(difference(run(&moved, &local), &at));
            index.push(j);
        }
        for j in 0..l {
            let mut moved = local.clone();
            moved[j] += STEP;
            jacobian.push(difference(run(&global, &moved), &at));
            index.push(g + block * l + j);
        }
        accumulate(&mut normal, &mut gradient, &index, &jacobian, &at);
    }
    (normal, gradient)
}

/// Solves `a x = b` for a symmetric positive definite `a` of size `b.len()` by Cholesky; `None`
/// when it is not positive definite.
fn cholesky_solve(mut a: Vec<f64>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for j in 0..n {
        let done: f64 = (0..j).map(|k| a[j * n + k] * a[j * n + k]).sum();
        let pivot = a[j * n + j] - done;
        if !(pivot > 0.0 && pivot.is_finite()) {
            return None;
        }
        let pivot = pivot.sqrt();
        a[j * n + j] = pivot;
        for i in j + 1..n {
            let (upper, lower) = a.split_at_mut(i * n);
            let dot: f64 = lower[..j]
                .iter()
                .zip(&upper[j * n..j * n + j])
                .map(|(p, q)| p * q)
                .sum();
            lower[j] = (lower[j] - dot) / pivot;
        }
    }
    for i in 0..n {
        let dot: f64 = (0..i).map(|k| a[i * n + k] * b[k]).sum();
        b[i] = (b[i] - dot) / a[i * n + i];
    }
    for i in (0..n).rev() {
        let dot: f64 = (i + 1..n).map(|k| a[k * n + i] * b[k]).sum();
        b[i] = (b[i] - dot) / a[i * n + i];
    }
    Some(b)
}

/// Moves `x` towards the least sum of squared residuals, for at most `iterations` accepted steps,
/// and returns that sum.
pub fn minimize(problem: &impl Problem, x: &mut [f64], iterations: usize) -> f64 {
    let n = x.len();
    let mut best = cost(problem, x);
    let mut damping = 1e-2;
    for _ in 0..iterations {
        let (normal, gradient) = normal_equations(problem, x);
        let trace: f64 = (0..n).map(|i| normal[i * n + i]).sum();
        let floor = 1e-6 * trace / n.max(1) as f64 + 1e-12;
        let mut gained = None;
        for _ in 0..8 {
            let mut damped = normal.clone();
            for i in 0..n {
                damped[i * n + i] += damping * (normal[i * n + i] + floor);
            }
            let step = cholesky_solve(damped, gradient.clone());
            if let Some(step) = step {
                let moved: Vec<f64> = x.iter().zip(&step).map(|(v, s)| v - s).collect();
                let now = cost(problem, &moved);
                if now < best {
                    gained = Some((best - now) / best.max(1e-30));
                    x.copy_from_slice(&moved);
                    best = now;
                    damping = (damping / 4.0).max(1e-7);
                    break;
                }
            }
            damping *= 6.0;
        }
        match gained {
            Some(gain) if gain > TOLERANCE => {}
            _ => break,
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `y = slope * t + offset` with one shared slope and an offset for each block.
    struct Lines {
        data: Vec<Vec<(f64, f64)>>,
    }

    impl Problem for Lines {
        fn globals(&self) -> usize {
            1
        }
        fn locals(&self) -> usize {
            1
        }
        fn blocks(&self) -> usize {
            self.data.len()
        }
        fn block(&self, block: usize, global: &[f64], local: &[f64], out: &mut Vec<f64>) {
            out.extend(
                self.data[block]
                    .iter()
                    .map(|(t, y)| global[0] * t + local[0] - y),
            );
        }
    }

    #[test]
    fn a_shared_slope_and_an_offset_per_block_are_found() {
        let data = [1.0, -2.0, 5.0]
            .map(|offset| {
                (0..10)
                    .map(|i| (f64::from(i), 0.7 * f64::from(i) + offset))
                    .collect()
            })
            .to_vec();
        let mut x = vec![0.0; 4];
        let cost = minimize(&Lines { data }, &mut x, 30);
        assert!(cost < 1e-10, "{cost}");
        for (got, want) in x.iter().zip([0.7, 1.0, -2.0, 5.0]) {
            assert!((got - want).abs() < 1e-5, "{x:?}");
        }
    }

    #[test]
    fn a_matrix_that_is_not_positive_definite_is_refused() {
        assert!(cholesky_solve(vec![1.0, 2.0, 2.0, 1.0], vec![1.0, 1.0]).is_none());
        let solved = cholesky_solve(vec![4.0, 2.0, 2.0, 3.0], vec![10.0, 9.0]);
        let solved = solved.unwrap_or_default();
        assert!((solved[0] - 1.5).abs() < 1e-12 && (solved[1] - 2.0).abs() < 1e-12);
    }
}
