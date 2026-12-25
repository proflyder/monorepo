package agenthub.protocol

import agenthub.proto.common.v1.VersionRange

object Versions {
    fun negotiate(ours: VersionRange, theirs: VersionRange): Int {
        val common = minOf(ours.max, theirs.max)
        val valid = theirs.min in 1..theirs.max && common >= maxOf(ours.min, theirs.min)
        ensure(valid, ContractViolation.Reason.VERSION)
        return common
    }
}
