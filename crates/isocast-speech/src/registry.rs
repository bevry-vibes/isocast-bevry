//! Model registry, cache paths, checksum verification and downloads.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result, anyhow, bail};
use flate2::read::GzDecoder;
use isocast_protocol::SpeechModelStatus;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// What a model does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelKind {
    Asr,
    Translate,
    Tts,
    Speaker,
    Matte,
}

impl ModelKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Asr => "asr",
            Self::Translate => "translate",
            Self::Tts => "tts",
            Self::Speaker => "speaker",
            Self::Matte => "matte",
        }
    }
}

/// One downloadable open-weight model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub kind: ModelKind,
    pub license: &'static str,
    pub subdir: &'static str,
    pub filename: &'static str,
    pub url: Option<&'static str>,
    pub sha256: Option<&'static str>,
    pub size: Option<u64>,
}

/// One additional file in a multi-file model directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelAsset {
    pub filename: &'static str,
    pub url: Option<&'static str>,
    pub sha256: Option<&'static str>,
    pub size: Option<u64>,
}

/// Additional files required alongside a model's primary file, keyed by model
/// id. Models without an entry are a single file.
pub static EXTRA_FILES: &[(&str, &[ModelAsset])] = &[
    (
        "cohere-nano",
        &[
            ModelAsset {
                filename: "encoder.onnx.data",
                url: Some(
                    "https://huggingface.co/rjwittams/cohere-transcribe-2-nano-onnx-q4/resolve/9cc0018099d977756fb517f2f03c118a7661b661/encoder.onnx.data",
                ),
                sha256: Some("e16816f27c11cfb0eb1f18ea5b74cf679a46cbea73710607368637e0b7ef63ff"),
                size: Some(237_529_088),
            },
            ModelAsset {
                filename: "decoder.onnx",
                url: Some(
                    "https://huggingface.co/rjwittams/cohere-transcribe-2-nano-onnx-q4/resolve/9cc0018099d977756fb517f2f03c118a7661b661/decoder.onnx",
                ),
                sha256: Some("f08f34ae80458cd74e5a5eae16947b8eeb0f3a569c5df50ce80955e72d35748e"),
                size: Some(36_711),
            },
            ModelAsset {
                filename: "decoder.onnx.data",
                url: Some(
                    "https://huggingface.co/rjwittams/cohere-transcribe-2-nano-onnx-q4/resolve/9cc0018099d977756fb517f2f03c118a7661b661/decoder.onnx.data",
                ),
                sha256: Some("2de24f541f534126dbda64d8d4eb2aa6dac2bcd8f210143736a7383e36d5405e"),
                size: Some(54_906_880),
            },
            ModelAsset {
                filename: "tokenizer.json",
                url: Some(
                    "https://raw.githubusercontent.com/rjwittams/earshot/1bbe47eaa50618d6bcc0599a164a4c35a00ba17f/app/assets/tokenizer.json",
                ),
                sha256: Some("7f70ce599e9f1d768ad1bc2fade074711718893584993d1e947ac4417694d3e9"),
                size: Some(174_739),
            },
        ],
    ),
    (
        "parakeet-redux",
        &[
            ModelAsset {
                filename: "decoder_joint-model.int8.onnx",
                url: Some(
                    "https://huggingface.co/Discourse/Discourse-STT/resolve/adea09a3f301fb6f057b3911541789a700d3a25f/redux-w2a8/decoder_joint-model.int8.onnx",
                ),
                sha256: Some("c729ceaebd43ef6581890079505d04ab5b40c0b7a87ca1f78ad6054c1eae3144"),
                size: Some(18_203_490),
            },
            ModelAsset {
                filename: "vocab.txt",
                url: Some(
                    "https://huggingface.co/Discourse/Discourse-STT/resolve/adea09a3f301fb6f057b3911541789a700d3a25f/redux-w2a8/vocab.txt",
                ),
                sha256: Some("d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d"),
                size: Some(93_939),
            },
        ],
    ),
    (
        "parakeet-ultra",
        &[
            ModelAsset {
                filename: "decoder_joint-model.int8.onnx",
                url: Some(
                    "https://huggingface.co/Discourse/Discourse-STT/resolve/adea09a3f301fb6f057b3911541789a700d3a25f/ultra-q4/decoder_joint-model.int8.onnx",
                ),
                sha256: Some("667ffde2242a560923cba6bc7f69ef03d736f8a36ca9588f2e6f9fa818cf2fc1"),
                size: Some(18_203_490),
            },
            ModelAsset {
                filename: "vocab.txt",
                url: Some(
                    "https://huggingface.co/Discourse/Discourse-STT/resolve/adea09a3f301fb6f057b3911541789a700d3a25f/ultra-q4/vocab.txt",
                ),
                sha256: Some("d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d"),
                size: Some(93_939),
            },
        ],
    ),
    (
        "peel-listen-1",
        &[
            ModelAsset {
                filename: "decoder.int8.onnx",
                url: Some(
                    "https://huggingface.co/BananaPeelLabs/peel-listen-1/resolve/main/71mb/decoder.int8.onnx",
                ),
                sha256: Some("f563130651337cc46c051b1610feca10c546efe0831d4a9e4add25b896543baa"),
                size: Some(1_317_934),
            },
            ModelAsset {
                filename: "joiner.int8.onnx",
                url: Some(
                    "https://huggingface.co/BananaPeelLabs/peel-listen-1/resolve/main/71mb/joiner.int8.onnx",
                ),
                sha256: Some("7aa80a0f34fc9892ced0786ca352e479462386dba265788535a198fa718b2cb7"),
                size: Some(261_395),
            },
            ModelAsset {
                filename: "tokens.txt",
                url: Some(
                    "https://huggingface.co/BananaPeelLabs/peel-listen-1/resolve/main/71mb/tokens.txt",
                ),
                sha256: Some("a238b7a0fa67aa6be998ca13dd129d69c50639970583e32232dd149e5448210a"),
                size: Some(5_180),
            },
        ],
    ),
    (
        "zonos3-mini",
        &[
            ModelAsset {
                filename: "zac-keep2.gguf",
                url: Some(
                    "https://huggingface.co/Zyphra/ZONOS3-Mini/resolve/main/gguf/zac-keep2.gguf",
                ),
                sha256: Some("834e5b70b88294afc3c702a478487e0664dcc6b574c16fc6167d72444aabeafd"),
                size: Some(452_325_440),
            },
            ModelAsset {
                filename: "spk-encoder.gguf",
                url: Some(
                    "https://huggingface.co/Zyphra/ZONOS3-Mini/resolve/main/gguf/spk-encoder.gguf",
                ),
                sha256: Some("9539f340b70be246005403b9c254732e180e85e0b3c57fb1973f0d6bc6c59bdc"),
                size: Some(45_385_728),
            },
        ],
    ),
    (
        "kirinki-110m",
        &[
            ModelAsset {
                filename: "decoder.onnx",
                url: Some(
                    "https://huggingface.co/FeanorLabs/Kirinki-110M/resolve/main/onnx/decoder.onnx",
                ),
                sha256: Some("0964f9de80f622876d210517de9f8a232a4266ad94dae4e47d2a75b8305f1788"),
                size: Some(15_752_956),
            },
            ModelAsset {
                filename: "joint_decision.onnx",
                url: Some(
                    "https://huggingface.co/FeanorLabs/Kirinki-110M/resolve/main/onnx/joint_decision.onnx",
                ),
                sha256: Some("6ed23fbb62b9856145b44e12e4035db1270907e768c129546decf0200ecc14ab"),
                size: Some(5_598_716),
            },
            ModelAsset {
                filename: "fb.bin",
                url: Some(
                    "https://huggingface.co/FeanorLabs/Kirinki-110M/resolve/main/onnx/fb.bin",
                ),
                sha256: Some("d3f0cf738c16426a00527ccc43eaa6e705f8d9ee5ea3066f7d598e26528e4cd8"),
                size: Some(82_240),
            },
            ModelAsset {
                filename: "window.bin",
                url: Some(
                    "https://huggingface.co/FeanorLabs/Kirinki-110M/resolve/main/onnx/window.bin",
                ),
                sha256: Some("fe7adea534011c430ed2130bc0dd3595d1fe8f6a21a24ed0be5ef48043401f98"),
                size: Some(1_600),
            },
            ModelAsset {
                filename: "parakeet_vocab.json",
                url: Some(
                    "https://huggingface.co/FeanorLabs/Kirinki-110M/resolve/main/onnx/parakeet_vocab.json",
                ),
                sha256: Some("e98fcf64e05e1e2d67941a35e8034034b672773f33a28e6d1414a304ced5ecad"),
                size: Some(11_054),
            },
        ],
    ),
    (
        "echo-air",
        &[
            ModelAsset {
                filename: "config.json",
                url: Some(
                    "https://huggingface.co/webAI-Official/Echo-Air/resolve/main/config.json",
                ),
                sha256: Some("b5d0f88353638370d94035b7d73d7d6577c0554d78f8d7ecfd40490aae39ae85"),
                size: Some(4_634),
            },
            ModelAsset {
                filename: "tokenizer.json",
                url: Some(
                    "https://huggingface.co/webAI-Official/Echo-Air/resolve/main/tokenizer.json",
                ),
                sha256: Some("691a00068fa7b989f2f3e5ae5daa2d1a5bb319f2d5360deafcfb19a8bb6e7936"),
                size: Some(277_967),
            },
            ModelAsset {
                filename: "default-voice.safetensors",
                url: Some(
                    "https://huggingface.co/webAI-Official/Echo-Air/resolve/main/default-voice.safetensors",
                ),
                sha256: Some("dc537478eaadc1a5257fcda2e3501ab81e14c111a5d95a5838f350db2afd0f1a"),
                size: Some(256_136),
            },
        ],
    ),
    (
        "atlas-tts",
        &[
            ModelAsset {
                filename: "front.bin",
                url: Some(
                    "https://huggingface.co/devpatel19/atlas-tts/resolve/main/atlas_tts/data/front.bin",
                ),
                sha256: Some("c542d979e4bfc434d19783f423eecdac8f5bad75bf2e71b63e6e9aebdd8c8004"),
                size: Some(5_134_366),
            },
            ModelAsset {
                filename: "size.txt",
                url: Some(
                    "https://huggingface.co/devpatel19/atlas-tts/resolve/main/atlas_tts/data/size.txt",
                ),
                sha256: Some("078e269defcddb6ca412acb855d99d99868dd0e15e61eed31b7e6ebcc2df9190"),
                size: Some(62),
            },
        ],
    ),
];

/// The models the native speech subsystem knows about.
pub const MODELS: &[ModelSpec] = &[
    ModelSpec {
        id: "whisper-small-en",
        name: "Whisper small.en q5_1",
        kind: ModelKind::Asr,
        license: "MIT",
        subdir: "whisper",
        filename: "ggml-small.en-q5_1.bin",
        url: Some(
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en-q5_1.bin",
        ),
        sha256: Some("bfdff4894dcb76bbf647d56263ea2a96645423f1669176f4844a1bf8e478ad30"),
        size: Some(190_098_681),
    },
    ModelSpec {
        id: "whisper-small",
        name: "Whisper small multilingual q5_1",
        kind: ModelKind::Asr,
        license: "MIT",
        subdir: "whisper",
        filename: "ggml-small-q5_1.bin",
        url: Some("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin"),
        sha256: Some("ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb"),
        size: Some(190_085_487),
    },
    ModelSpec {
        id: "arbotts-nina",
        name: "ArboTTS Nina v3.0.0",
        kind: ModelKind::Tts,
        license: "Apache-2.0",
        subdir: "arbotts",
        filename: "arbotts_v3_nina_fp32.onnx",
        url: Some(
            "https://github.com/ARBO-TEAM/arboTTS/releases/download/v3.0.0/arbotts_v3_nina_fp32.onnx",
        ),
        sha256: Some("27c8d32d25c6ac85aad9e924533ba3d2fde307f9ac380ec43b47f2027b312e68"),
        size: Some(63_516_051),
    },
    ModelSpec {
        id: "arbotts-omar",
        name: "ArboTTS Omar v3.1.0",
        kind: ModelKind::Tts,
        license: "Apache-2.0",
        subdir: "arbotts",
        filename: "arbotts_v3_omar_fp32.onnx",
        url: Some(
            "https://github.com/ARBO-TEAM/arboTTS/releases/download/v3.1.0/arbotts_v3_omar_fp32.onnx",
        ),
        sha256: Some("1eedc8adf9c65f6847a76e73b27c96d8c5c4377bd1e174df97fe920513427837"),
        size: Some(63_516_051),
    },
    ModelSpec {
        id: "opus-mt-en-id-encoder",
        name: "OPUS-MT English to Indonesian encoder",
        kind: ModelKind::Translate,
        license: "Apache-2.0",
        subdir: "opus-mt-en-id",
        filename: "encoder_model_quantized.onnx",
        url: Some(
            "https://huggingface.co/Xenova/opus-mt-en-id/resolve/main/onnx/encoder_model_quantized.onnx",
        ),
        sha256: Some("9bfc9cf0f400f86ec11da24b2f56380fcfabab17fb2dbcf7bb4c1754b7076e24"),
        size: Some(47_674_781),
    },
    ModelSpec {
        id: "opus-mt-en-id-decoder",
        name: "OPUS-MT English to Indonesian decoder",
        kind: ModelKind::Translate,
        license: "Apache-2.0",
        subdir: "opus-mt-en-id",
        filename: "decoder_model_quantized.onnx",
        url: Some(
            "https://huggingface.co/Xenova/opus-mt-en-id/resolve/main/onnx/decoder_model_quantized.onnx",
        ),
        sha256: Some("d46dea5d13bec5ed7552baa5c0917e0d3dfa32e14fb7f09eae534c50d0cfb42f"),
        size: Some(54_576_321),
    },
    ModelSpec {
        id: "opus-mt-en-id-tokenizer",
        name: "OPUS-MT English to Indonesian tokenizer",
        kind: ModelKind::Translate,
        license: "Apache-2.0",
        subdir: "opus-mt-en-id",
        filename: "tokenizer.json",
        url: Some("https://huggingface.co/Xenova/opus-mt-en-id/resolve/main/tokenizer.json"),
        sha256: Some("a14ba2391d9a1a4be8d6515590d1dcdf548a7701caf2eb431070784f23e06861"),
        size: Some(5_291_338),
    },
    ModelSpec {
        id: "opus-mt-id-en-encoder",
        name: "OPUS-MT Indonesian to English encoder",
        kind: ModelKind::Translate,
        license: "Apache-2.0",
        subdir: "opus-mt-id-en",
        filename: "encoder_model_quantized.onnx",
        url: Some(
            "https://huggingface.co/Xenova/opus-mt-id-en/resolve/main/onnx/encoder_model_quantized.onnx",
        ),
        sha256: Some("c5ab889ecf81e120e53f0f39800c0609d8d77b6c4a32212d73a85e3cfeb66293"),
        size: Some(47_674_782),
    },
    ModelSpec {
        id: "opus-mt-id-en-decoder",
        name: "OPUS-MT Indonesian to English decoder",
        kind: ModelKind::Translate,
        license: "Apache-2.0",
        subdir: "opus-mt-id-en",
        filename: "decoder_model_quantized.onnx",
        url: Some(
            "https://huggingface.co/Xenova/opus-mt-id-en/resolve/main/onnx/decoder_model_quantized.onnx",
        ),
        sha256: Some("e72a8b1062477950b6464b1fcfb37a99c196618e5bb67222451472ea52e98090"),
        size: Some(54_576_322),
    },
    ModelSpec {
        id: "opus-mt-id-en-tokenizer",
        name: "OPUS-MT Indonesian to English tokenizer",
        kind: ModelKind::Translate,
        license: "Apache-2.0",
        subdir: "opus-mt-id-en",
        filename: "tokenizer.json",
        url: Some("https://huggingface.co/Xenova/opus-mt-id-en/resolve/main/tokenizer.json"),
        sha256: Some("a14ba2391d9a1a4be8d6515590d1dcdf548a7701caf2eb431070784f23e06861"),
        size: Some(5_291_338),
    },
    ModelSpec {
        id: "ecapa-voxceleb",
        name: "ECAPA-TDNN VoxCeleb speaker embedding",
        kind: ModelKind::Speaker,
        license: "Apache-2.0",
        subdir: "ecapa",
        filename: "ecapa-any-length.onnx",
        url: Some(
            "https://huggingface.co/kenrunio/transcriber-speaker-onnx/resolve/4467ef1f92829ca0ff4bbdaa70d31f7d7d25c12c/ecapa-any-length.onnx",
        ),
        sha256: Some("700b63064ee98981186f59f247d28e56f7f6ab265d8b50ebb450db5a8ce21dc7"),
        size: Some(84_251_116),
    },
    ModelSpec {
        id: "modnet-photographic",
        name: "MODNet photographic",
        kind: ModelKind::Matte,
        license: "Apache-2.0",
        subdir: "modnet",
        filename: "modnet_photographic.onnx",
        url: None,
        sha256: Some("5069a5e306b9f5e9f4f2b0360264c9f8ea13b257c7c39943c7cf6a2ec3a102ae"),
        size: Some(25_969_398),
    },
    ModelSpec {
        id: "tinyasr-en",
        name: "TinyASR English pack (en/es/it/pt)",
        kind: ModelKind::Asr,
        license: "Apache-2.0",
        subdir: "tinyasr",
        filename: "en-es-it-pt.tzf",
        url: Some(
            "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/en-es-it-pt.tzf.gz",
        ),
        sha256: Some("93d31b5893148bc52012611ad0075fd84d1b51eee5b32bac8fca39fa1c8afdf3"),
        size: Some(36_923_569),
    },
    ModelSpec {
        id: "tinyasr-id",
        name: "TinyASR Indonesian pack (id/ms)",
        kind: ModelKind::Asr,
        license: "Apache-2.0",
        subdir: "tinyasr",
        filename: "id-ms.tzf",
        url: Some(
            "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/id-ms.tzf.gz",
        ),
        sha256: Some("6cf71c6dff66da4e56b82cba4aa1b2042674cd3da3ba599e84e9fdf9b3533b3b"),
        size: Some(37_020_915),
    },
    ModelSpec {
        id: "tinyasr-vad",
        name: "Silero VAD for TinyASR",
        kind: ModelKind::Asr,
        license: "Apache-2.0 AND MIT",
        subdir: "tinyasr",
        filename: "silero_vad.onnx",
        url: Some(
            "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/silero_vad.onnx.gz",
        ),
        sha256: Some("f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31"),
        size: Some(2_204_103),
    },
    ModelSpec {
        id: "tinyasr-lid",
        name: "tinylid spoken language identification",
        kind: ModelKind::Asr,
        license: "Apache-2.0",
        subdir: "tinyasr",
        filename: "tinylid.bin",
        url: Some(
            "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/tinylid.bin.gz",
        ),
        sha256: Some("fd4535843d26625a3267b5ca269e145007c62188da718672930bb409653e64bc"),
        size: Some(4_443_098),
    },
    ModelSpec {
        id: "peel-listen-1",
        name: "Peel Listen 1 English ASR (71 MB)",
        kind: ModelKind::Asr,
        license: "Apache-2.0",
        subdir: "peel-listen-1",
        filename: "encoder.int8.onnx",
        url: Some(
            "https://huggingface.co/BananaPeelLabs/peel-listen-1/resolve/main/71mb/encoder.int8.onnx",
        ),
        sha256: Some("1d4aebf88769c32a29b0c57a27b66cb6e857b2816a42543f44715a92bb903299"),
        size: Some(69_150_050),
    },
    ModelSpec {
        id: "cohere-nano",
        name: "Cohere Transcribe 2.0 Nano (4-bit ONNX)",
        kind: ModelKind::Asr,
        license: "Apache-2.0",
        subdir: "cohere-nano",
        filename: "encoder.onnx",
        url: Some(
            "https://huggingface.co/rjwittams/cohere-transcribe-2-nano-onnx-q4/resolve/9cc0018099d977756fb517f2f03c118a7661b661/encoder.onnx",
        ),
        sha256: Some("54c4b2730e5ab9d4aa07fe8fe5f2c12d6119be672cfe2fab8a3dab5e4caff162"),
        size: Some(863_923),
    },
    ModelSpec {
        id: "parakeet-redux",
        name: "Parakeet Redux (2-bit ONNX, 25 European languages)",
        kind: ModelKind::Asr,
        license: "CC-BY-4.0",
        subdir: "parakeet-redux",
        filename: "encoder-model.onnx",
        url: Some(
            "https://huggingface.co/Discourse/Discourse-STT/resolve/adea09a3f301fb6f057b3911541789a700d3a25f/redux-w2a8/encoder-model.onnx",
        ),
        sha256: Some("24abd7ae5e82a3328de6c780ea21010460d14bc1c8a17e5c9c3bc031c381a712"),
        size: Some(189_998_739),
    },
    ModelSpec {
        id: "parakeet-ultra",
        name: "Parakeet Ultra (4-bit ONNX, 25 European languages)",
        kind: ModelKind::Asr,
        license: "CC-BY-4.0",
        subdir: "parakeet-ultra",
        filename: "encoder-model.onnx",
        url: Some(
            "https://huggingface.co/Discourse/Discourse-STT/resolve/adea09a3f301fb6f057b3911541789a700d3a25f/ultra-q4/encoder-model.onnx",
        ),
        sha256: Some("40265cd6754f44f3deed117fa551eed69b974233b1c28c9b5a46750d0e27f648"),
        size: Some(392_976_086),
    },
    ModelSpec {
        id: "zonos3-mini",
        name: "ZONOS3-Mini multilingual TTS (GGUF)",
        kind: ModelKind::Tts,
        license: "Apache-2.0",
        subdir: "zonos3-mini",
        filename: "backbone-ptq.gguf",
        url: Some("https://huggingface.co/Zyphra/ZONOS3-Mini/resolve/main/gguf/backbone-ptq.gguf"),
        sha256: Some("66fceb6d73a8c30bde80249e4112bb308380ab7f3384fa11c8e4048115e4ceec"),
        size: Some(663_150_624),
    },
    ModelSpec {
        id: "kirinki-110m",
        name: "Kirinki-110M English ASR (INT8 ONNX)",
        kind: ModelKind::Asr,
        license: "CC-BY-4.0 AND Apache-2.0",
        subdir: "kirinki-110m",
        filename: "encoder.int8.onnx",
        url: Some(
            "https://huggingface.co/FeanorLabs/Kirinki-110M/resolve/main/onnx/encoder.int8.onnx",
        ),
        sha256: Some("30301478ed2c0f911c72f721bfd4d6adef471f22714bd3ef6a8bf56a1b356cb7"),
        size: Some(171_686_196),
    },
    ModelSpec {
        id: "echo-air",
        name: "Echo-Air English TTS (GGUF)",
        kind: ModelKind::Tts,
        license: "webAI-Non-Commercial-License-1.0",
        subdir: "echo-air",
        filename: "model.q4k.gguf",
        url: Some("https://huggingface.co/webAI-Official/Echo-Air/resolve/main/model.q4k.gguf"),
        sha256: Some("ef1b486d7072d3dbd4634b6f846cd818e6fa129a819e928da23e7287b0920fba"),
        size: Some(55_075_168),
    },
    ModelSpec {
        id: "atlas-tts",
        name: "atlas-tts English TTS (native helper)",
        kind: ModelKind::Tts,
        license: "Apache-2.0",
        subdir: "atlas-tts",
        filename: "weights.bin",
        url: Some(
            "https://huggingface.co/devpatel19/atlas-tts/resolve/main/atlas_tts/data/weights.bin",
        ),
        sha256: Some("407e36c0568e2cb517cd6605ab99eeca32c0d65f558205f7a2c3fbf9b69cfc04"),
        size: Some(3781184),
    },
];

/// Locate a model in the cache.
#[derive(Debug, Clone)]
pub struct ModelRegistry {
    root: PathBuf,
}

impl Default for ModelRegistry {
    fn default() -> Self {
        Self::new(default_cache_root())
    }
}

impl ModelRegistry {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn spec(id: &str) -> Result<&'static ModelSpec> {
        MODELS
            .iter()
            .find(|spec| spec.id == id)
            .ok_or_else(|| anyhow!("unknown model {id:?}"))
    }

    pub fn specs(&self) -> &'static [ModelSpec] {
        MODELS
    }

    fn extra_files(spec: &ModelSpec) -> &'static [ModelAsset] {
        EXTRA_FILES
            .iter()
            .find(|(id, _)| *id == spec.id)
            .map_or(&[], |(_, files)| *files)
    }

    /// Every file that makes up a model: its primary file plus any extras.
    pub fn assets(spec: &ModelSpec) -> Vec<ModelAsset> {
        let mut out = vec![ModelAsset {
            filename: spec.filename,
            url: spec.url,
            sha256: spec.sha256,
            size: spec.size,
        }];
        out.extend_from_slice(Self::extra_files(spec));
        out
    }

    /// The cache directory for a model.
    pub fn dir(&self, spec: &ModelSpec) -> PathBuf {
        self.root.join(spec.subdir)
    }

    /// The expected path of one file of a model in the cache.
    pub fn file_path(&self, spec: &ModelSpec, filename: &str) -> PathBuf {
        self.dir(spec).join(filename)
    }

    /// The expected path of a model's primary file in the cache.
    pub fn path(&self, spec: &ModelSpec) -> PathBuf {
        self.file_path(spec, spec.filename)
    }

    fn verify_file(path: &Path, expected: Option<&str>) -> Result<bool> {
        let Some(expected) = expected else {
            return Ok(path.is_file());
        };
        if !path.is_file() {
            return Ok(false);
        }
        Ok(sha256_file(path)?.eq_ignore_ascii_case(expected))
    }

    /// Whether the model files exist and match their recorded sizes.
    pub fn status(&self, spec: &ModelSpec) -> SpeechModelStatus {
        // The matte model is compiled into isocast-engine rather than
        // downloaded into the cache; it is ready without a cache file.
        if spec.id == "modnet-photographic" {
            return SpeechModelStatus {
                id: spec.id.into(),
                name: spec.name.into(),
                kind: spec.kind.label().into(),
                license: spec.license.into(),
                installed: true,
                path: Some("bundled in isocast-engine (tract)".into()),
                progress: None,
                error: None,
            };
        }
        let assets = Self::assets(spec);
        let mut error = None;
        for asset in &assets {
            let path = self.file_path(spec, asset.filename);
            let meta = fs::metadata(&path).ok();
            if meta.is_none() {
                error = Some(format!("model not cached: {}", path.display()));
                break;
            }
            if let (Some(meta), Some(size)) = (&meta, asset.size)
                && meta.len() != size
            {
                error = Some(format!(
                    "model size is {} bytes, expected {}",
                    meta.len(),
                    size
                ));
                break;
            }
        }
        let installed = error.is_none();
        let shown_path = if assets.len() > 1 {
            self.dir(spec)
        } else {
            self.path(spec)
        };
        SpeechModelStatus {
            id: spec.id.into(),
            name: spec.name.into(),
            kind: spec.kind.label().into(),
            license: spec.license.into(),
            installed,
            path: installed.then(|| shown_path.to_string_lossy().into_owned()),
            progress: None,
            error,
        }
    }

    pub fn statuses(&self) -> Vec<SpeechModelStatus> {
        MODELS.iter().map(|spec| self.status(spec)).collect()
    }

    /// Verify all model files' SHA-256 against the registry records.
    pub fn verify(&self, spec: &ModelSpec) -> Result<bool> {
        for asset in Self::assets(spec) {
            let path = self.file_path(spec, asset.filename);
            if !Self::verify_file(&path, asset.sha256)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Ensure the model is cached and verified; download it when missing or
    /// invalid. Calls on_progress(downloaded_bytes, total_bytes).
    pub fn ensure(
        &self,
        spec: &ModelSpec,
        on_progress: &mut dyn FnMut(u64, u64),
    ) -> Result<PathBuf> {
        let assets = Self::assets(spec);
        let total: u64 = assets.iter().map(|asset| asset.size.unwrap_or(0)).sum();
        let all_cached = assets.iter().all(|asset| {
            let path = self.file_path(spec, asset.filename);
            path.is_file() && Self::verify_file(&path, asset.sha256).unwrap_or(false)
        });
        if all_cached {
            let done = if assets.len() == 1 {
                fs::metadata(self.path(spec))
                    .map(|meta| meta.len())
                    .unwrap_or(total)
            } else {
                total
            };
            on_progress(done, total.max(done));
            return Ok(self.path(spec));
        }
        let mut completed = 0u64;
        for asset in assets {
            let path = self.file_path(spec, asset.filename);
            if path.is_file() && Self::verify_file(&path, asset.sha256).unwrap_or(false) {
                completed += asset
                    .size
                    .unwrap_or_else(|| fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0));
                continue;
            }
            let Some(url) = asset.url else {
                bail!(
                    "{} is not cached at {} and has no download URL",
                    spec.name,
                    path.display()
                );
            };
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("creating {}", parent.display()))?;
            }
            let partial = path.with_extension(format!(
                "{}.part",
                path.extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
            ));
            let mut response = ureq::get(url)
                .call()
                .map_err(|err| anyhow!("downloading {}: {err}", spec.name))?;
            let mut reader: Box<dyn Read + '_> = if url.ends_with(".gz") {
                Box::new(GzDecoder::new(response.body_mut().as_reader()))
            } else {
                Box::new(response.body_mut().as_reader())
            };
            let mut file = File::create(&partial)
                .with_context(|| format!("creating {}", partial.display()))?;
            let mut hasher = Sha256::new();
            let mut buffer = [0u8; 64 * 1024];
            let mut read = 0u64;
            loop {
                let n = reader
                    .read(&mut buffer)
                    .map_err(|err| anyhow!("downloading {}: {err}", spec.name))?;
                if n == 0 {
                    break;
                }
                hasher.update(&buffer[..n]);
                file.write_all(&buffer[..n])
                    .with_context(|| format!("writing {}", partial.display()))?;
                read += n as u64;
                on_progress(completed + read, total.max(completed + read));
            }
            file.sync_all()
                .with_context(|| format!("syncing {}", partial.display()))?;
            drop(file);
            let actual = hex(&hasher.finalize());
            if let Some(expected) = asset.sha256
                && !actual.eq_ignore_ascii_case(expected)
            {
                let _ = fs::remove_file(&partial);
                bail!(
                    "{} checksum mismatch: got {actual}, expected {expected}",
                    spec.name
                );
            }
            fs::rename(&partial, &path)
                .with_context(|| format!("installing {}", path.display()))?;
            completed += read;
        }
        Ok(self.path(spec))
    }
}

/// The platform cache root, overridden by ISOCAST_CACHE_DIR or XDG_CACHE_HOME.
pub fn default_cache_root() -> PathBuf {
    if let Ok(root) = std::env::var("ISOCAST_CACHE_DIR")
        && !root.is_empty()
    {
        return PathBuf::from(root).join("models");
    }
    if let Ok(root) = std::env::var("XDG_CACHE_HOME")
        && !root.is_empty()
    {
        return PathBuf::from(root).join("isocast").join("models");
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if cfg!(target_os = "macos")
        && let Some(home) = &home
    {
        return home
            .join("Library")
            .join("Caches")
            .join("dev.isocast.bevry")
            .join("models");
    }
    home.unwrap_or_else(|| PathBuf::from("."))
        .join(".cache")
        .join("isocast")
        .join("models")
}

/// Hex SHA-256 of a file.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 1 << 20];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A small helper for cache timestamps in status/reporting.
pub fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    fn temp_dir(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "isocast-speech-{name}-{}-{}",
            std::process::id(),
            modified(&std::env::temp_dir())
                .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn registry_resolves_platform_paths_and_reports_missing_models() {
        let root = temp_dir("paths");
        let registry = ModelRegistry::new(&root);
        let spec = ModelRegistry::spec("whisper-small-en").unwrap();
        let path = registry.path(spec);
        assert!(path.ends_with("whisper/ggml-small.en-q5_1.bin"));
        let status = registry.status(spec);
        assert!(!status.installed);
        assert!(status.error.unwrap().contains("not cached"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn verify_and_ensure_accept_files_with_the_recorded_checksum() {
        let root = temp_dir("verify");
        let registry = ModelRegistry::new(&root);
        let spec = ModelSpec {
            id: "test-model",
            name: "Test model",
            kind: ModelKind::Asr,
            license: "MIT",
            subdir: "test",
            filename: "tiny.bin",
            url: None,
            sha256: Some("2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"),
            size: Some(5),
        };
        let path = registry.path(&spec);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"hello").unwrap();
        assert!(registry.verify(&spec).unwrap());
        assert!(registry.status(&spec).installed);
        let mut progress = Vec::new();
        let found = registry
            .ensure(&spec, &mut |done, total| progress.push((done, total)))
            .unwrap();
        assert_eq!(found, path);
        assert_eq!(progress, vec![(5, 5)]);
        fs::write(&path, b"world").unwrap();
        assert!(!registry.verify(&spec).unwrap());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn ensure_downloads_verifies_and_installs_over_http() {
        let root = temp_dir("download");
        let registry = ModelRegistry::new(&root);
        let content = b"tiny model bytes";
        let digest = {
            let mut h = Sha256::new();
            h.update(content);
            hex(&h.finalize())
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let body = content.to_vec();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request);
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
            stream.write_all(&body).unwrap();
            let _ = stream.flush();
        });
        let url: &'static str = Box::leak(format!("http://{addr}/tiny.bin").into_boxed_str());
        let sha: &'static str = Box::leak(digest.into_boxed_str());
        let spec = ModelSpec {
            id: "test-download",
            name: "Test download",
            kind: ModelKind::Asr,
            license: "MIT",
            subdir: "test",
            filename: "tiny.bin",
            url: Some(url),
            sha256: Some(sha),
            size: Some(content.len() as u64),
        };
        let mut progress = Vec::new();
        let path = registry
            .ensure(&spec, &mut |done, total| progress.push((done, total)))
            .unwrap();
        server.join().unwrap();
        assert_eq!(fs::read(&path).unwrap(), content);
        assert!(registry.status(&spec).installed);
        assert!(!progress.is_empty());
        let _ = fs::remove_dir_all(root);
    }
}
