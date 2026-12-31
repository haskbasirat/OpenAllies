# Development 10 · Windows v14 startup measurements

The third Windows run recorded all **1,028 standard unit and object definitions** in their original order, including their combat values. The averages stayed the same from the start of combat-value calculation to the end of loading. All four observations showed 53-bit precision and rounding to nearest.

The test used a fresh profile and a separate copy of the game with dgVoodoo. Ten original archives were unchanged before and after the run. An independent check also confirmed that all 54 copied files matched their originals. The game closed normally.

The first two attempts and an empty file inventory were excluded. The figures describe this Windows configuration only. No battle ran, and this measurement alone does not show whether OpenAllies produced the same combat values.

## Windows references

Microsoft Learn documentation for [Windows events](https://learn.microsoft.com/en-us/windows/win32/debug/debugging-events), [event handling](https://learn.microsoft.com/en-us/windows/win32/api/debugapi/nf-debugapi-continuedebugevent), [process shutdown](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-terminateprocess), [thread state](https://learn.microsoft.com/en-us/windows/win32/api/wow64apiset/nf-wow64apiset-wow64getthreadcontext) and [32-bit context data](https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-wow64_context).
