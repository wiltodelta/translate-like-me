import Foundation
@preconcurrency import MLX
import MLXAudioCore
@preconcurrency import MLXNN

// Whisper's encoder and decoder under the parameter names of the MLX conversion,
// so its weights load without remapping. The SDK's own Whisper hides both, and
// with them the language scores and the timestamps this app decodes by.
struct WhisperNetworkConfig: Decodable {
    let mels: Int
    let audioState: Int
    let audioHeads: Int
    let audioLayers: Int
    let vocabulary: Int
    let textContext: Int
    let textState: Int
    let textHeads: Int
    let textLayers: Int
    let quantization: BaseConfiguration.Quantization

    enum CodingKeys: String, CodingKey {
        case mels = "n_mels", audioState = "n_audio_state", audioHeads = "n_audio_head"
        case audioLayers = "n_audio_layer", vocabulary = "n_vocab", textContext = "n_text_ctx"
        case textState = "n_text_state", textHeads = "n_text_head", textLayers = "n_text_layer"
        case quantization
    }
}

typealias WhisperKeyValues = (keys: MLXArray, values: MLXArray)

private final class WhisperAttention: Module {
    @ModuleInfo(key: "query") var query: Linear
    @ModuleInfo(key: "key") var key: Linear
    @ModuleInfo(key: "value") var value: Linear
    @ModuleInfo(key: "out") var out: Linear
    private let heads: Int

    init(width: Int, heads: Int) {
        self.heads = heads
        _query.wrappedValue = Linear(width, width)
        _key.wrappedValue = Linear(width, width, bias: false)
        _value.wrappedValue = Linear(width, width)
        _out.wrappedValue = Linear(width, width)
    }

    private func split(_ x: MLXArray) -> MLXArray {
        x.reshaped([x.dim(0), x.dim(1), heads, -1]).transposed(0, 2, 1, 3)
    }

    func project(_ x: MLXArray) -> WhisperKeyValues { (split(key(x)), split(value(x))) }

    func attend(_ x: MLXArray, to memory: WhisperKeyValues, causal: Bool = false) -> MLXArray {
        let queries = split(query(x))
        let attended = MLXFast.scaledDotProductAttention(
            queries: queries, keys: memory.keys, values: memory.values,
            scale: 1 / Float(queries.dim(3)).squareRoot(), mask: causal ? .causal : .none
        )
        return out(attended.transposed(0, 2, 1, 3).reshaped([x.dim(0), x.dim(1), -1]))
    }
}

private final class WhisperBlock: Module {
    @ModuleInfo(key: "attn") var attention: WhisperAttention
    @ModuleInfo(key: "attn_ln") var attentionNorm: LayerNorm
    @ModuleInfo(key: "cross_attn") var crossAttention: WhisperAttention?
    @ModuleInfo(key: "cross_attn_ln") var crossAttentionNorm: LayerNorm?
    @ModuleInfo(key: "mlp1") var expand: Linear
    @ModuleInfo(key: "mlp2") var contract: Linear
    @ModuleInfo(key: "mlp_ln") var feedForwardNorm: LayerNorm

    init(width: Int, heads: Int, crossAttends: Bool) {
        _attention.wrappedValue = WhisperAttention(width: width, heads: heads)
        _attentionNorm.wrappedValue = LayerNorm(dimensions: width)
        _crossAttention.wrappedValue = crossAttends ? WhisperAttention(width: width, heads: heads) : nil
        _crossAttentionNorm.wrappedValue = crossAttends ? LayerNorm(dimensions: width) : nil
        _expand.wrappedValue = Linear(width, width * 4)
        _contract.wrappedValue = Linear(width * 4, width)
        _feedForwardNorm.wrappedValue = LayerNorm(dimensions: width)
    }

    private func feedForward(_ x: MLXArray) -> MLXArray { x + contract(gelu(expand(feedForwardNorm(x)))) }

    func encode(_ x: MLXArray) -> MLXArray {
        let normalized = attentionNorm(x)
        return feedForward(x + attention.attend(normalized, to: attention.project(normalized)))
    }

    func decode(_ x: MLXArray, audio: WhisperKeyValues, past: inout WhisperKeyValues?) -> MLXArray {
        let normalized = attentionNorm(x)
        var memory = attention.project(normalized)
        if let past {
            memory = (concatenated([past.keys, memory.keys], axis: 2),
                      concatenated([past.values, memory.values], axis: 2))
        }
        past = memory
        var hidden = x + attention.attend(normalized, to: memory, causal: x.dim(1) > 1)
        if let crossAttention, let crossAttentionNorm {
            hidden += crossAttention.attend(crossAttentionNorm(hidden), to: audio)
        }
        return feedForward(hidden)
    }
}

private final class WhisperAudioEncoder: Module {
    @ModuleInfo(key: "conv1") var conv1: Conv1d
    @ModuleInfo(key: "conv2") var conv2: Conv1d
    @ModuleInfo(key: "blocks") var blocks: [WhisperBlock]
    @ModuleInfo(key: "ln_post") var norm: LayerNorm
    private let positions: Sinusoid

    // Fixed, so the conversion leaves it out of the weights. A bare array here
    // would count as a parameter the weights lack.
    private struct Sinusoid { let values: MLXArray }

    init(config: WhisperNetworkConfig) {
        let width = config.audioState
        _conv1.wrappedValue = Conv1d(inputChannels: config.mels, outputChannels: width, kernelSize: 3, padding: 1)
        _conv2.wrappedValue = Conv1d(inputChannels: width, outputChannels: width, kernelSize: 3, stride: 2, padding: 1)
        _blocks.wrappedValue = (0..<config.audioLayers).map { _ in
            WhisperBlock(width: width, heads: config.audioHeads, crossAttends: false)
        }
        _norm.wrappedValue = LayerNorm(dimensions: width)
        let half = width / 2
        let rates = exp(MLXArray(0..<half).asType(.float32) * (-log(Float(10_000)) / Float(half - 1)))
        let steps = MLXArray(0..<(WhisperAudioFeatures.frames / 2)).asType(.float32)
        let angles = steps.expandedDimensions(axis: 1) * rates
        positions = Sinusoid(values: concatenated([sin(angles), cos(angles)], axis: 1))
    }

    func callAsFunction(_ mel: MLXArray) -> MLXArray {
        var hidden = gelu(conv2(gelu(conv1(mel))))
        hidden += positions.values.asType(hidden.dtype)
        for (index, block) in blocks.enumerated() {
            hidden = block.encode(hidden)
            // As one graph, the layers queue faster than they run and hold their
            // intermediates together, which raises peak memory.
            if index % 4 == 3 { eval(hidden) }
        }
        return norm(hidden)
    }
}

private final class WhisperTextDecoder: Module {
    @ModuleInfo(key: "token_embedding") var embedding: Embedding
    @ParameterInfo(key: "positional_embedding") var positions: MLXArray
    @ModuleInfo(key: "blocks") var blocks: [WhisperBlock]
    @ModuleInfo(key: "ln") var norm: LayerNorm

    init(config: WhisperNetworkConfig) {
        _embedding.wrappedValue = Embedding(embeddingCount: config.vocabulary, dimensions: config.textState)
        _positions.wrappedValue = MLXArray.zeros([config.textContext, config.textState])
        _blocks.wrappedValue = (0..<config.textLayers).map { _ in
            WhisperBlock(width: config.textState, heads: config.textHeads, crossAttends: true)
        }
        _norm.wrappedValue = LayerNorm(dimensions: config.textState)
    }
}

final class WhisperNetwork: Module {
    // One window's audio, projected once for every decoder layer and shared by all its decodes.
    struct Audio { fileprivate let memory: [WhisperKeyValues] }

    // The tokens decoded so far.
    struct Session {
        fileprivate let audio: Audio
        fileprivate var past: [WhisperKeyValues?]
        fileprivate var count = 0

        init(_ audio: Audio) {
            self.audio = audio
            past = Array(repeating: nil, count: audio.memory.count)
        }
    }

    @ModuleInfo(key: "encoder") private var encoder: WhisperAudioEncoder
    @ModuleInfo(key: "decoder") private var decoder: WhisperTextDecoder
    private let features: WhisperAudioFeatures

    init(root: URL) throws {
        let config = try JSONDecoder().decode(WhisperNetworkConfig.self,
                                              from: Data(contentsOf: root.appendingPathComponent("config.json")))
        features = WhisperAudioFeatures(mels: config.mels)
        _encoder.wrappedValue = WhisperAudioEncoder(config: config)
        _decoder.wrappedValue = WhisperTextDecoder(config: config)
        super.init()
        quantize(model: self, groupSize: config.quantization.groupSize, bits: config.quantization.bits)
        var weights = try MLX.loadArrays(url: root.appendingPathComponent("model.safetensors"))
        weights["alignment_heads"] = nil
        try update(parameters: ModuleParameters.unflattened(weights), verify: .all)
        eval(self)
    }

    func encode(_ window: ArraySlice<Float>) -> Audio {
        let hidden = encoder(features(window).asType(.float16))
        let memory = decoder.blocks.compactMap { $0.crossAttention?.project(hidden) }
        eval(memory.flatMap { [$0.keys, $0.values] })
        return Audio(memory: memory)
    }

    // Scores of the next token after each of the `last` newest tokens.
    func decode(_ tokens: [Int], in session: inout Session, last: Int = 1) -> [[Float]] {
        let end = session.count + tokens.count
        var hidden = decoder.embedding(MLXArray(tokens.map(Int32.init)).expandedDimensions(axis: 0))
            + decoder.positions[session.count..<end]
        for (index, block) in decoder.blocks.enumerated() {
            hidden = block.decode(hidden, audio: session.audio.memory[index], past: &session.past[index])
        }
        session.count = end
        let kept = decoder.norm(hidden[0, (tokens.count - last)...])
        let scores = decoder.embedding.asLinear(kept).asType(.float32)
        let flat = scores.asArray(Float.self), width = flat.count / last
        return (0..<last).map { Array(flat[($0 * width)..<(($0 + 1) * width)]) }
    }
}

struct WhisperAudioFeatures {
    static let samples = 30 * 16_000
    static let frames = samples / hop
    private static let hop = 160
    private static let length = 400
    private let window: MLXArray
    private let filters: MLXArray

    init(mels: Int) {
        let phase = MLXArray(0..<Self.length).asType(.float32) * (2 * Float.pi / Float(Self.length))
        window = 0.5 * (1 - cos(phase))
        filters = melFilters(sampleRate: 16_000, nFft: Self.length, nMels: mels, fMin: 0, fMax: 8_000,
                             norm: "slaney", melScale: .slaney)
        eval(window, filters)
    }

    func callAsFunction(_ audio: ArraySlice<Float>) -> MLXArray {
        var padded = Array(audio.prefix(Self.samples))
        padded += [Float](repeating: 0, count: Self.samples - padded.count)
        // The reference drops the last frame of the centered transform.
        let spectrum = stft(audio: MLXArray(padded), window: window, nFft: Self.length, hopLength: Self.hop)
        let power = abs(spectrum[..<Self.frames]).square()
        let mel = log10(maximum(matmul(power, filters), 1e-10))
        return ((maximum(mel, mel.max() - 8) + 4) / 4).expandedDimensions(axis: 0)
    }
}
