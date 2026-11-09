#[cfg(test)]
mod caching {
    use taffy::prelude::*;
    use taffy_test_helpers::{new_test_tree, test_measure_function, TestNodeContext};

    const NODE_CONTEXT: TestNodeContext = TestNodeContext::fixed(50.0, 50.0);

    #[test]
    fn measure_count_flexbox() {
        let mut taffy = new_test_tree();

        let leaf = taffy.new_leaf_with_context(Style::default(), NODE_CONTEXT).unwrap();

        let mut node = taffy.new_with_children(Style::DEFAULT, &[leaf]).unwrap();
        for _ in 0..100 {
            node = taffy.new_with_children(Style::DEFAULT, &[node]).unwrap();
        }

        taffy.compute_layout_with_measure(node, Size::MAX_CONTENT, test_measure_function).unwrap();

        assert_eq!(taffy.get_node_context_mut(leaf).unwrap().count, 4);
    }

    #[test]
    #[cfg(feature = "grid")]
    fn measure_count_grid() {
        let mut taffy = new_test_tree();

        let style = || Style { display: Display::Grid, ..Default::default() };
        let leaf = taffy.new_leaf_with_context(style(), NODE_CONTEXT).unwrap();

        let mut node = taffy.new_with_children(Style::DEFAULT, &[leaf]).unwrap();
        for _ in 0..100 {
            node = taffy.new_with_children(Style::DEFAULT, &[node]).unwrap();
        }

        taffy.compute_layout_with_measure(node, Size::MAX_CONTENT, test_measure_function).unwrap();
        assert_eq!(taffy.get_node_context_mut(leaf).unwrap().count, 4);
    }

    /// A text of 40 characters, 6 wide and 12 high, that breaks after any character.
    fn measure_text(known: Size<Option<f32>>, available: Size<AvailableSpace>) -> Size<f32> {
        let width = known.width.unwrap_or(match available.width {
            AvailableSpace::MinContent => 0.0,
            AvailableSpace::MaxContent => f32::INFINITY,
            AvailableSpace::Definite(width) => width,
        });
        let per_line = ((width / 6.0).floor() as usize).clamp(1, 40);
        Size { width: per_line as f32 * 6.0, height: 40usize.div_ceil(per_line) as f32 * 12.0 }
    }

    #[test]
    fn a_node_at_its_min_content_width_does_not_keep_the_height_of_the_min_content_probe() {
        let mut taffy: TaffyTree<bool> = TaffyTree::new();
        let text = taffy.new_leaf_with_context(Style::default(), true).unwrap();
        let bar = taffy
            .new_leaf(Style { size: Size { width: length(160.0), height: length(4.0) }, ..Default::default() })
            .unwrap();
        // The column is 240 wide at max-content, so it shrinks to its min-content width, 160, which
        // is the width of the bar.
        let column = taffy
            .new_with_children(Style { flex_direction: FlexDirection::Column, ..Default::default() }, &[text, bar])
            .unwrap();
        let root = taffy
            .new_with_children(
                Style { size: Size { width: length(160.0), height: auto() }, ..Default::default() },
                &[column],
            )
            .unwrap();

        taffy
            .compute_layout_with_measure(root, Size::MAX_CONTENT, |known, available, _, context, _| match context {
                Some(true) => measure_text(known, available),
                _ => Size::ZERO,
            })
            .unwrap();

        // At 160 the text has 26 characters on each line, so it uses 2 lines.
        assert_eq!(taffy.layout(text).unwrap().size, Size { width: 160.0, height: 24.0 });
        assert_eq!(taffy.layout(column).unwrap().size, Size { width: 160.0, height: 28.0 });
    }
}
