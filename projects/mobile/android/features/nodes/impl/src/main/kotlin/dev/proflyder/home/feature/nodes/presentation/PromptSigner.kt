package dev.proflyder.home.feature.nodes.presentation

import agenthub.proto.channel.v1.GrantStatement
import dev.proflyder.home.core.devicekey.DeviceSignatureResult
import dev.proflyder.home.core.devicekey.SigningKey
import dev.proflyder.home.feature.nodes.hub.ApprovalAsk
import dev.proflyder.home.feature.nodes.hub.ApprovalSigner
import dev.proflyder.home.feature.nodes.identity.NodeKeys
import java.security.Signature
import kotlinx.coroutines.CompletableDeferred

internal class SignaturePrompt(
    val nodeName: String,
    val statement: GrantStatement,
    val signature: Signature,
    val payload: ByteArray,
)

internal class PromptSigner(
    private val keys: NodeKeys,
    private val show: (SignaturePrompt) -> Unit,
    private val dismiss: () -> Unit,
) : ApprovalSigner {
    private var pending: CompletableDeferred<DeviceSignatureResult>? = null

    override suspend fun sign(ask: ApprovalAsk): DeviceSignatureResult =
        when (val key = keys.approvalSignature(ask.record.approvalAlias)) {
            is SigningKey.Failed -> DeviceSignatureResult.Failed(key.reason)
            is SigningKey.Ready -> prompt(SignaturePrompt(ask.record.name, ask.statement, key.signature, ask.signedBytes))
        }

    fun finish(result: DeviceSignatureResult) {
        pending?.complete(result)
        pending = null
    }

    private suspend fun prompt(prompt: SignaturePrompt): DeviceSignatureResult {
        val answer = CompletableDeferred<DeviceSignatureResult>()
        pending = answer
        show(prompt)
        answer.invokeOnCompletion { if (it != null) dismiss() }
        return runCatching { answer.await() }.onFailure { answer.cancel() }.getOrThrow()
    }
}
