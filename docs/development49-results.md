# Development 49 performance and gameplay checks

**Smoother battles on large maps.** In our 15-minute Southern Europe test, the new build averaged **5.81 times the frame rate** of Development 48.

| Measurement | Development 48 | Development 49 |
| --- | ---: | ---: |
| Average FPS | 68.2 | **396.3** |
| Final minute FPS | 18.5 | **312.7** |
| Average game speed at 400% | 321% | **400%** |
| Frames longer than 50 ms | 3,584 | **2** |

We ran each build once on the same Windows PC at 1440p with Modern Ultra graphics, one idle player and 15 AI commanders. The camera stayed at the starting base. In a separate free-for-all, we averaged 380% speed and 359.3 FPS during 15 seconds with camera movement. Performance varies with hardware and battle conditions.

## How we tested

Southern Europe, 1024 × 1024, seed 566837051. Two teams of eight, the same starting positions and commanders. The PC used a Core Ultra 7 270K Plus and GeForce RTX 5070 Ti with Windows x64, Vulkan, 2560 × 1440, 4× MSAA and VSync off. No frame cap.

We compared the published Windows Development 48 client with the local Development 49 performance candidate using four simulation workers and four view workers. The local candidate used profile-guided optimization. The downloadable builds use the standard release workflow. Results may vary by build, OS and CPU.

Both runs switched to 400% after two warmup steps. We counted 900 seconds of in-game frame intervals from the start marker after loading. FPS includes camera and animation frames between simulation updates. Game speed is measured separately and rounded to a whole percent. At 100% the game advances 16 steps per second. At 400% it aims for 64. The 99th percentile frame time dropped from 72.48 ms to 7.33 ms.

### What we tested

The game clock, total objects, live objects and regiment counts matched at all 46,393 shared simulation steps in the performance comparison. In a separate saved battle, the new client matched all 35,111 shared command packets and all 530 shared checkpoints of the preceding local build, including 77 after loading the save. These checks cover the tested scenarios.

The local Windows client test suite passed 591 tests with 30 ignored. The tests cover speed controls, paused restores, order timing, pointer input and camera movement. The maximum live setting is 400%.
