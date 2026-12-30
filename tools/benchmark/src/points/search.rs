//! The search for the few constants of a rule: the training score is not smooth, so it is
//! minimised without derivatives.

/// Nelder-Mead minimisation of `f` from `start` with the first steps `steps`, for about
/// `evaluations` evaluations. Returns the best point and its value.
pub fn nelder_mead(
    f: impl Fn(&[f64]) -> f64,
    start: &[f64],
    steps: &[f64],
    evaluations: usize,
) -> (Vec<f64>, f64) {
    let n = start.len();
    let mut used = 0;
    let mut eval = |p: Vec<f64>| {
        used += 1;
        let v = f(&p);
        (p, v)
    };
    let mut simplex = vec![eval(start.to_vec())];
    for i in 0..n {
        let mut p = start.to_vec();
        p[i] += steps[i];
        simplex.push(eval(p));
    }
    let mut spent = n + 1;
    while spent < evaluations {
        simplex.sort_by(|a, b| a.1.total_cmp(&b.1));
        let centre: Vec<f64> = (0..n)
            .map(|i| simplex[..n].iter().map(|(p, _)| p[i]).sum::<f64>() / n as f64)
            .collect();
        let worst = simplex[n].clone();
        let along = |t: f64| -> Vec<f64> {
            centre
                .iter()
                .zip(&worst.0)
                .map(|(c, w)| c + t * (c - w))
                .collect()
        };
        let reflected = eval(along(1.0));
        spent += 1;
        if reflected.1 < simplex[0].1 {
            let expanded = eval(along(2.0));
            spent += 1;
            simplex[n] = if expanded.1 < reflected.1 {
                expanded
            } else {
                reflected
            };
        } else if reflected.1 < simplex[n - 1].1 {
            simplex[n] = reflected;
        } else {
            let inside = reflected.1 >= worst.1;
            let contracted = eval(along(if inside { -0.5 } else { 0.5 }));
            spent += 1;
            if contracted.1 < worst.1.min(reflected.1) {
                simplex[n] = contracted;
            } else {
                let best = simplex[0].0.clone();
                for vertex in simplex.iter_mut().skip(1) {
                    let p = best
                        .iter()
                        .zip(&vertex.0)
                        .map(|(b, v)| b + 0.5 * (v - b))
                        .collect();
                    *vertex = eval(p);
                    spent += 1;
                }
            }
        }
    }
    simplex.sort_by(|a, b| a.1.total_cmp(&b.1));
    simplex.swap_remove(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nelder_mead_finds_the_bottom_of_a_bowl() {
        let (p, v) = nelder_mead(
            |p| (p[0] - 1.0).powi(2) + 3.0 * (p[1] + 2.0).powi(2),
            &[0.0, 0.0],
            &[0.5, 0.5],
            300,
        );
        assert!(v < 1e-6 && (p[0] - 1.0).abs() < 1e-3 && (p[1] + 2.0).abs() < 1e-3);
    }
}
