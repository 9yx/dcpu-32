//! Reverse a forward segmentation without changing its element boundaries.

const BATCH: usize = 32;

/// Visit the right half of each range first, keeping a checkpoint for its
/// left half. Small ranges are scanned once into a fixed-size stack buffer.
pub(super) fn ranks<I: Iterator + Clone>(input: I) -> impl Iterator<Item = I::Item>
where
    I::Item: Copy,
{
    let count = input.clone().count();
    let mut pending = [const { None }; usize::BITS as usize];
    let mut depth = 1usize;
    pending[0] = Some((input, count));
    let mut batch = [None; BATCH];
    let mut remaining = 0usize;
    core::iter::from_fn(move || {
        if remaining == 0 {
            depth = depth.checked_sub(1)?;
            let (mut input, mut count) = pending[depth].take()?;
            while count > BATCH {
                let left = count / 2;
                pending[depth] = Some((input.clone(), left));
                depth += 1;
                for _ in 0..left {
                    input.next()?;
                }
                count -= left;
            }
            for slot in &mut batch[..count] {
                *slot = Some(input.next()?);
            }
            remaining = count;
        }
        remaining = remaining.checked_sub(1)?;
        batch[remaining].take()
    })
}
