# Using the desk

A desk is a canvas of cards (nodes) and the connections between them. You can have any number of
desks; the header lists them.

## Cards and connections

- Double-click the canvas (or use **+ Node**) to add a node; click it to edit it in the side panel.
- Drag the dot on a node's right edge onto another node to connect them. The toolbar picks
  *depends on* (arrow, checked for cycles) or *relates to* (dashed).
  Dropping the dot on empty canvas creates a new connected node.
- Each node has a status you set yourself: todo, doing, blocked or done.
- Every open tab is updated live; concurrent edits of the same node are detected (no silent overwrite).

## Hiding and filtering

**Hide** (side panel) puts a card away, whatever its status. The toolbar's **Show: done · hidden**
filters choose whether done cards and hidden cards appear on the desk (a view setting per desk).

## Moving cards between desks

- **+ Desk link** adds a card that stands for another desk (e.g. an *Archive*). Drop a card on it to
  move the card there; double-click it to open that desk. Connections to cards that stay behind
  attach to the desk link, or become card links (`#12`) on both cards, or both (see **Settings**).
  When the cards meet again on one desk, their connection comes back and those stand-ins go.
- **Move to desk** in the side panel moves a card to any desk: through a desk link to that desk if
  there is one on this desk (as if dropped on it), otherwise its connections are only remembered.
  The side panel lists a card's **connections on other desks** (click to open the other card, × to forget).
