# Vegetation

`bevy_vegetation` ([crate](../crates/bevy_vegetation)) grows plants while
the game runs: conifers, broadleaved trees and tufts of grass, at four
levels of detail, from a photograph of a few leaves and one of bark. Where
they stand is the scatter crate's ([scatter.md](scatter.md)). The Forest is
made with them ([forest.md](forest.md)); a pack asks for them with
`[[species]]` and `[[growth]]` ([packs.md](packs.md)).

Metres, Y up. A plant's foot is its origin.

## A species

A `Species` is a kind of plant: its `Shape` (form, height, how far the crown
reaches out and where it begins, how long a leaf card is, how leafy), the
textures of its bark and of its leaves, tints for each, how many variants,
and a seed. Once its textures have loaded it is grown (`Grown`): each
variant is a plant grown from its own seed, with its meshes at each level
and the materials they are drawn with. The same seed grows the same plant
on every machine.

## Growing

A plant is a skeleton of nodes (a point, its radius, the node it grew from)
and a list of leaf cards.

- **Conifers** have a straight trunk with whorls of branches, longest at
  the bottom of the crown and shorter to the top, drooping low down and
  rising high up, with sprigs of needles along them, and dead stubs below
  the crown.
- **Broadleaved trees** have a trunk up to the crown, and over it branches
  grown by space colonisation (Runions, Lane and Prusinkiewicz, 2007).
  Points are scattered through the crown, more the leafier the tree; each
  step, every point pulls on the branch tip nearest it within its reach,
  each tip grows a step towards the points pulling on it, and a point a
  tip has reached is gone. The crown fills from inside, branches do not
  cross, and the tree has the crown's shape without being drawn into it.
  Each branch is as thick as the branches it carries need it to be.
- **Grass** is a tuft of blades from one spot (24 at the finest level, half
  as many at each level after, each wider), each a strip of three pieces
  that leans out and bends further towards its tip. A blade's normal is
  mostly up, so a tuft is lit as the ground under it nearly is: grass lit
  blade by blade is a field of stripes.

## Leaves

A leaf texture is a sheet of leaves with nothing between them (ambientCG's
leaf sets are). Each opaque island on it is a card. A broadleaved tree has
tens of thousands of leaves, too many to draw one card each for a forest, so
its cards are twigs: three twigs are drawn from the single leaves on the
CPU when the tree is grown, each leaf turned out from its twig and laid over
the ones before, its normals turned with it. The tree carries the twigs.

Cut-out leaves lose their edges in the small mip levels of an ordinary
texture: what is a leaf at full size averages to half a leaf and drops
under the cut. Their mip levels keep the share of each level that is leaf
the same as at full size, so a far crown is as full as a near one.

## Levels of detail

Four levels. A coarser level has fewer sides to a branch (8, 6, 4, 3),
leaves out the thinner branches (under 6 mm, 2, 5 and 12 cm of radius), and
keeps fewer leaves: about half at level 1, a fifth at 2, a fifteenth at 3,
each drawn larger so the crown covers what it did. The scatter crate picks
the level for each copy from its size on screen.

## Wind

Every vertex carries, in its colour, how much it sways (nothing at the foot
of a trunk, most at the tip of a thin branch), where in its sway it is (the
same along a branch, so a branch moves as one), and how much it flutters (a
leaf's tip). The vertex shader moves it by the `Wind`: its velocity, gusts,
how far the plants bend, and how much the leaves flutter. It does so in the
main pass and in the prepass alike, with the time of this frame and of the
one before, so shadows and depth move with the plant and its motion vectors
are right for TAA and the upscalers. The demo sets the `Wind` from the
weather's.

## The material

`FoliageMaterial` is Bevy's `StandardMaterial` extended with the sway, for
bark and leaves alike. Leaves are cut out at half their opacity and drawn
from both sides. Everything else (light, shadows, the sky's light, ambient
occlusion) is Bevy's own.

## What it is not

- **Plants are grown once.** They do not grow while the game runs, and the
  wind bends them; nothing breaks.
- **No light through leaves.** A leaf lit from behind is as dark as one in
  its own shade.
- **No impostors.** A far tree is still a mesh at its coarsest level.
- **Levels change at once.** No cross-fade between them.

7 tests cover the atlas's cards, the twigs, a tree's levels and the wind in
its vertex colours.
