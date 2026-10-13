# i-slint-renderer-software 1.18.1, patched

Slint's software renderer, which draws LANShare's window. Unmodified copy
from crates.io except for one change in `draw_functions.rs`
(`draw_rounded_rectangle_line`, marked `LANShare:`):

- On lines through the sides of a rounded shape with a border, each pixel
  is drawn once, from how much of it lies inside the outer edge and how much
  inside the inner edge. Before, the two anti-aliased edges of a thin border
  were blended one after the other into the same pixels, so curves (pill
  buttons, chips) came out beaded: darker dots along the arc.

Redo this change when upgrading Slint.
