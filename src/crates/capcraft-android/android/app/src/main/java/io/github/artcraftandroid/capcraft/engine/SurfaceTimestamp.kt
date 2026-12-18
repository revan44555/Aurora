package io.github.artcraftandroid.capcraft.engine

import java.math.BigInteger

/**
 * Converts a decoded stream PTS in seconds to Android Image.timestamp.
 *
 * MediaCodec carries presentation timestamps in microseconds. ImageReader
 * exposes the corresponding Surface timestamp in nanoseconds, so the source
 * rational must first be rounded to the nearest microsecond. Converting
 * directly to nanoseconds can produce a false mismatch for time bases such
 * as 1/90_000.
 */
internal fun surfaceTimestampNs(numerator: Long, denominator: Long): Long {
    require(denominator > 0) { "A Surface PTS must have a positive denominator." }

    val scaledMicros = BigInteger.valueOf(numerator).multiply(MICROS_PER_SECOND)
    val divisor = BigInteger.valueOf(denominator)
    val division = scaledMicros.abs().divideAndRemainder(divisor)
    val roundedMicros = if (division[1].shiftLeft(1) >= divisor) {
        division[0].add(BigInteger.ONE)
    } else {
        division[0]
    }
    val signedMicros = if (scaledMicros.signum() < 0) roundedMicros.negate() else roundedMicros
    return signedMicros.multiply(THOUSAND).longValueExact()
}

private val MICROS_PER_SECOND = BigInteger.valueOf(1_000_000L)
private val THOUSAND = BigInteger.valueOf(1_000L)
