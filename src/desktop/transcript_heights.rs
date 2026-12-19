//! Two levels of measured heights for offscreen runs. An interactive page
//! disables its containing sum, but adjacent pages can still be skipped.
const PAGES: usize = 32;

#[derive(Default)]
pub(super) struct Heights {
    pub(super) pages: Vec<Option<f32>>,
    sums: Vec<Option<f32>>,
}

impl Heights {
    pub fn clear(&mut self) {
        self.truncate(0);
    }

    pub fn truncate(&mut self, pages: usize) {
        self.pages.truncate(pages);
        self.sums.truncate(pages / PAGES);
    }

    pub fn push(&mut self, height: Option<f32>) {
        self.pages.push(height);
        if self.pages.len().is_multiple_of(PAGES) {
            self.sums
                .push(self.pages[self.pages.len() - PAGES..].iter().copied().sum());
        }
    }

    pub fn set(&mut self, page: usize, height: Option<f32>) {
        if self.pages[page] == height {
            return;
        }
        self.pages[page] = height;
        let group = page / PAGES;
        if let Some(total) = self.sums.get_mut(group) {
            *total = self.pages[group * PAGES..(group + 1) * PAGES]
                .iter()
                .copied()
                .sum();
        }
    }

    /// Return the number of complete pages and their height. The caller
    /// protects visible rows and any range targeted by a command.
    pub fn skip(&self, start: usize, allowed: impl Fn(usize, usize, f32) -> bool) -> (usize, f32) {
        let mut page = start;
        let mut total = 0.;
        while let Some(&Some(height)) = self.pages.get(page) {
            if page.is_multiple_of(PAGES)
                && let Some(&Some(sum)) = self.sums.get(page / PAGES)
                && allowed(page, page + PAGES, total + sum)
            {
                total += sum;
                page += PAGES;
            } else if allowed(page, page + 1, total + height) {
                total += height;
                page += 1;
            } else {
                break;
            }
        }
        (page - start, total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measured_pages_interactive_rows_and_tail_rebuilds_keep_their_offsets() {
        let mut h = Heights::default();
        for i in 0..3 * PAGES + 1 {
            h.push(Some(i as f32));
        }
        let check = |h: &Heights| {
            for start in [0, 1, PAGES, 2 * PAGES] {
                for stop in 0..=h.pages.len() {
                    let (count, total) = h.skip(start, |_, end, _| end <= stop);
                    let expected = h
                        .pages
                        .iter()
                        .skip(start)
                        .take(stop.saturating_sub(start))
                        .map_while(|p| *p)
                        .collect::<Vec<_>>();
                    assert_eq!((count, total), (expected.len(), expected.iter().sum()));
                }
            }
        };
        check(&h);
        h.set(PAGES + 3, None);
        check(&h);
        h.set(PAGES + 3, Some(501.));
        check(&h);
        h.truncate(2 * PAGES - 1);
        h.push(Some(37.));
        check(&h);
        assert_eq!(h.skip(0, |_, _, height| height <= 10.), (5, 10.));
    }
}
