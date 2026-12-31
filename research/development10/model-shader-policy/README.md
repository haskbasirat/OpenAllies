# Development 10 · Animated model selection

The team checked which version of a model the game selected with different graphics settings. The reference comparison covered **648 cases** across the original game and v14 at three precision settings. Another 18 cases examined startup defaults.

A test without a game window passed on an NVIDIA GeForce RTX 3080 using Vulkan. It covered changed graphics preferences, missing settings and a graphics session that had ended. The same build passed three camera checks, two model checks and one check each for session validity and model radius.

The tested renderer used models with precomputed animation frames. The results did not cover hardware-driven character animation, the original Direct3D 9 rendering path or a full battle.
