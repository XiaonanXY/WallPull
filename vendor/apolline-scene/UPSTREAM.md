# Apolline Scene source

The runtime source is from [Apolline Scene 0.2.0](https://github.com/Pisosenie/apolline-scene/tree/06e29f506be70760831b96c4d380c55a79570a28), commit `06e29f506be70760831b96c4d380c55a79570a28`. Its MIT and Apache-2.0 licenses are included.

The WallPull copy uses Windows `localtime_s` for the SceneScript local clock. It checks that an asset is a regular file before opening it on non-Unix platforms so it can report a useful error for directories. This copy contains the runtime source and build manifest. Upstream examples and test fixtures are available in the linked revision.

WallPull validates planar MDLV21 meshes with a single material and grouped indices. Effects on plain solids sample the authored fill before final scene opacity. The vertex effect projection uses the layer's scene placement.

One published version of the Simple Audio Bars vertex shader contains an unmatched preprocessor directive. WallPull corrects just that directive after matching the resource name and the complete source's SHA-256 with normalized line endings. Other malformed shader sources remain unsupported.
