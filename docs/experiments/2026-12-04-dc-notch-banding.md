# 2026-12-04: banding at the receiver's centre frequency

## Question

What causes the wavy horizontal bands on bright skin that remained after the line comb, with noise reduction off?

## Setup

- Adapter: T3U Plus at USB 3, host AGC
- Signal: analog VTX on R4 (5769 MHz) on the desk; Nathan's hand in frame for two captures, `hand20.aviq` and `hand40.aviq` (4 s each, carrier 1 MHz below the adapter's 5770 MHz centre); then the desk at 40 MS/s with the centre at 5770 and at 5780

## Method

Decoded both rates; frames at three AGC levels (rms 545, 725, 953); a raw discriminator image with no video processing; I/Q imbalance from E[z²]; mean |z| binned by instantaneous frequency; then the same scene tuned 11 MHz off and mixed back in software.

## Results

- 20 and 40 MS/s band alike, so the 20 MS/s filter isn't the cause. Levels 545, 725 and 953 band alike, so overload isn't either.
- The bands are in the raw discriminator output, before any decoder processing.
- I/Q image about -52 dB: negligible. DC offset -58 dB.
- Mean |z| dips from about 900 to 830, and its standard deviation rises from about 90 to 150-157, when the instantaneous frequency is 0.5-1.5 MHz above the carrier: the adapter's own centre. The receiver notches DC, and FM video sitting there distorts. Bright skin sat at that frequency.
- With the centre 11 MHz above the carrier (`--freq 5779` at 40 MS/s, shift rewritten), the ripple on a white tape roll is gone; tuned to its centre, it's there.
- Cost of 40 MS/s: wvrx-live 40 % of a core (31 % at 20 MS/s), wvrx-iq about 40 % (mostly system time moving 160 MB/s of int16 down the pipe). USB 320 MB/s per adapter.

## Verdict

Adopted: wvrx-iq defaults to 40 MS/s with the hardware centre 10 MHz above the carrier (`--offset`, 0 at 20 MS/s), and writes the carrier's shift so wvrx-live mixes it back.

## Next

Win back CPU: mix and halfband in wvrx-iq, or hand samples over shared memory instead of a pipe. At 20 MS/s no offset fits every channel on the 5 MHz tuning grid.
