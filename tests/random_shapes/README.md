# Random shapes

To check random deku types, run:

```sh
tests/random_shapes/run.sh FIRST_SEED PROGRAMS SHAPES INPUTS
```

For example, `run.sh 1 24 50 300` makes 24 programs of 50 types each, and checks
each type with 300 inputs. It takes about a minute on 16 cores. It needs Python 3,
and CI does not run it.

`generate.py` writes each type two times: `Fast`, which can use the batched reads
and writes, and `Slow`, whose fields are each read and written on their own.
`src/lib.rs` lists the checks.

A finding names its type, such as `s7_12` for the type 12 of seed 7. To see the
type, search for that name in `src/bin/seed_7.rs`. A type that does not compile is
also a finding, and `errors.log` has the error.

The generator does not make `temp`, `skip`, `map`, `until`, `bits_read`,
`bytes_read` or custom readers and writers. It needs the `bits` feature.

[FINDINGS.md](FINDINGS.md) lists the bugs that it found.
