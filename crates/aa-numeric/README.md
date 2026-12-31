# aa-numeric

Use `Binary` for finite arithmetic with an explicit precision. For repeated
work each tick, `Fast` is a copyable, allocation-free alternative with the
same arithmetic, error handling, signed zeros and binary32 results.
`Binary` shares its arithmetic foundation with `aa-economy/src/binary.rs`.

## Inputs and results

Both types accept binary32 and binary64 bit patterns and signed or unsigned
32-bit integers. Select `Precision::Single24`, `Double53` or `Extended64`
when an operation requires a precision. Results round to the nearest value
with ties to even.

The operations include addition, subtraction, multiplication, division,
comparison, square root, remainder, binary32 storage and checked truncation
to a signed 32-bit integer. Square root retains the requested precision
until storage. Remainder uses a truncated quotient and keeps the dividend's
sign, including negative zero.

Arithmetic supports zero and normal extended values with exponents from
−16,382 through 16,383. Extended subnormals, nonfinite inputs, division
by zero, other rounding modes and floating-point exception flags are
outside the supported domain. Binary32 storage supports gradual underflow
and signed zero. Integer and binary32 overflow return errors.

## Tests and performance

The arithmetic tests include 234 synthetic cases across the three precision
modes, plus domain and truncation checks. There are 3,267 square-root and
3,696 remainder comparisons with hardware results. For 1,188 wide-exponent
cases, an earlier reference disagreed with both hardware and exact integer
arithmetic. Those cases remain documented in `research/phase5-numeric`.
Gameplay callers need their own tests for body, movement and random draws.

`tests/fast.rs` compares both types on reference cases and randomized inputs,
including exponent limits, ties at each precision and chains of operations.
Set `AA_FAST_CASES` to vary the sample count. The ignored benchmark
`benchmark_fast_against_binary` previously measured about 2 ns per operation
at 53 bits (13 to 105 times faster than `Binary`) and 18 to 60 ns at 64 bits.
Timings depend on the machine and workload.
