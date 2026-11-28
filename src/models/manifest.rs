//! Exact model files: fixed commits and SHA-256 hashes, so a change upstream can't reach this app.
//! Generated from the files the Python version was tested with.

use super::{ModelFile, ModelSet};

pub const SPEECH: ModelSet = ModelSet {
    repo: "OpenVoiceOS/primeline-parakeet-onnx",
    revision: "411093fba73540a11c451841a8e7922c13b0fb00",
    files: &[
        ModelFile {
            name: "config.json",
            sha256: "db59e29a3c1fde6a081bf04965e72bba26cd65be1aee65b064360df8aef468e5",
            size: 121,
        },
        ModelFile {
            name: "vocab.txt",
            sha256: "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d",
            size: 93939,
        },
        ModelFile {
            name: "decoder_joint-model.int8.onnx",
            sha256: "aeb26569504884d6ec81af217d9e02c6d36e9609667a0bb51d66c523d965e27b",
            size: 18300628,
        },
        ModelFile {
            name: "encoder-model.int8.onnx",
            sha256: "7037f389319341aab946b763fc4cd5eaa28c8d9bf89cec5c4ccb7ddadbf194ef",
            size: 654131364,
        },
        ModelFile {
            name: "encoder-model.onnx",
            sha256: "b69e86661d9388db6cbe9ab8e267c85213c35bab59cc944f6cb65c536973befc",
            size: 887117,
        },
        ModelFile {
            name: "encoder-model.onnx.data",
            sha256: "41be5757711eda98cd75adbcc4c71f97044808a7e08b2c6bc0c618dc6496a996",
            size: 2476376064,
        },
    ],
};

pub const SEGMENTATION: ModelSet = ModelSet {
    repo: "csukuangfj/sherpa-onnx-pyannote-segmentation-3-0",
    revision: "9403a6902bb58e3d5ae8c7e77c3422de279db2e0",
    files: &[ModelFile {
        name: "model.onnx",
        sha256: "220ad67ca923bef2fa91f2390c786097bf305bceb5e261d4af67b38e938e1079",
        size: 5992913,
    }],
};

pub const EMBEDDING: ModelSet = ModelSet {
    repo: "csukuangfj/speaker-embedding-models",
    revision: "0743f301363dec56491a490f6d6cbc9d67f9a3bf",
    files: &[
        ModelFile {
            name: "3dspeaker_speech_eres2net_sv_en_voxceleb_16k.onnx",
            sha256: "c59158379255ad66e161679cca6af8d52d51e389e3224ab7d7a7baae295c2db5",
            size: 26485263,
        },
        ModelFile {
            name: "nemo_en_titanet_large.onnx",
            sha256: "d51abcf31717ef28162f26acb9d44dd4127c3d44c9b8624f699f3425daca8e77",
            size: 101405493,
        },
        ModelFile {
            name: "3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx",
            sha256: "357a834f702b80161e5b981182c038e18553c1f2ca752ed6cec2052365d4129b",
            size: 29596978,
        },
    ],
};

pub const LLM: ModelSet = ModelSet {
    repo: "OpenVINO/Qwen3-8B-int4-cw-ov",
    revision: "27ae5b116eb7e6df79bac2ca7b7c0c9f63f79cb7",
    files: &[
        ModelFile {
            name: "added_tokens.json",
            sha256: "c0284b582e14987fbd3d5a2cb2bd139084371ed9acbae488829a1c900833c680",
            size: 707,
        },
        ModelFile {
            name: "chat_template.jinja",
            sha256: "a55ee1b1660128b7098723e0abcd92caa0788061051c62d51cbe87d9cf1974d8",
            size: 4168,
        },
        ModelFile {
            name: "config.json",
            sha256: "ea744cdd40567da2635a279fcf95d542c2759a4e47a7b6b79fd52d1f11594f83",
            size: 1537,
        },
        ModelFile {
            name: "generation_config.json",
            sha256: "64d86df2173901c58389974bde21f7d2ab9eb7d79f35a337753329d39cf265c0",
            size: 214,
        },
        ModelFile {
            name: "merges.txt",
            sha256: "8831e4f1a044471340f7c0a83d7bd71306a5b867e95fd870f74d0c5308a904d5",
            size: 1671853,
        },
        ModelFile {
            name: "openvino_config.json",
            sha256: "f083223f8e5a89512541374c7622af163aaff07b11256388ccb52807799dcc9f",
            size: 520,
        },
        ModelFile {
            name: "openvino_detokenizer.bin",
            sha256: "d73093f72c80ebcaffb76a192727170ecd3c6a06c4df52df0e76b3f70ad9d7f7",
            size: 2189717,
        },
        ModelFile {
            name: "openvino_detokenizer.xml",
            sha256: "13247d687ad651e0d21285719896f24dcac206e1259863ad6eee493dc5217e90",
            size: 11650,
        },
        ModelFile {
            name: "openvino_model.bin",
            sha256: "362bb86370595018ecf80443de438c699f7f7598080cbde75b1b7d21e5e4c522",
            size: 4722490133,
        },
        ModelFile {
            name: "openvino_model.xml",
            sha256: "2972ce8f566298eaeebea6f503e0e2b5d72e16a3d32b8831a7eb43e65d1defc0",
            size: 3199814,
        },
        ModelFile {
            name: "openvino_tokenizer.bin",
            sha256: "63c613e041e2d7f84f7376d6b628b72c8af29259b4d1b27540035f0d9ef034b3",
            size: 5588835,
        },
        ModelFile {
            name: "openvino_tokenizer.xml",
            sha256: "cee34515686c4c8c44c1276c8279273c457cae68497a9f2a5bca531e1ff7296c",
            size: 28644,
        },
        ModelFile {
            name: "special_tokens_map.json",
            sha256: "76862e765266b85aa9459767e33cbaf13970f327a0e88d1c65846c2ddd3a1ecd",
            size: 613,
        },
        ModelFile {
            name: "tokenizer.json",
            sha256: "aeb13307a71acd8fe81861d94ad54ab689df773318809eed3cbe794b4492dae4",
            size: 11422654,
        },
        ModelFile {
            name: "tokenizer_config.json",
            sha256: "443bfa629eb16387a12edbf92a76f6a6f10b2af3b53d87ba1550adfcf45f7fa0",
            size: 5404,
        },
        ModelFile {
            name: "vocab.json",
            sha256: "ca10d7e9fb3ed18575dd1e277a2579c16d108e32f27439684afa0e10b1440910",
            size: 2776833,
        },
    ],
};

/// Whisper large-v3-turbo for OpenVINO, int8 (MIT).
pub const WHISPER: ModelSet = ModelSet {
    repo: "OpenVINO/whisper-large-v3-turbo-int8-ov",
    revision: "b568445dd5dc8c695bde596f8acbb4694fd6ba64",
    files: &[
        ModelFile {
            name: "added_tokens.json",
            sha256: "3c51f66c4c21f9e126970078f11ae77a78c74aee8df606ee9daba86e467108e0",
            size: 34648,
        },
        ModelFile {
            name: "config.json",
            sha256: "bfd92c097547ab12cb42abae8008be5a59a91fdc5ab39acce24489eb8a3e8a86",
            size: 1192,
        },
        ModelFile {
            name: "generation_config.json",
            sha256: "4617fcca458af3b91a103143aaac919c1ab6680b552d7abd10811b7248bd77b4",
            size: 3767,
        },
        ModelFile {
            name: "merges.txt",
            sha256: "2df2990a395e35e8dfbc7511e08c12d56018d8d04691e0133e5d63b21e154dc6",
            size: 493869,
        },
        ModelFile {
            name: "normalizer.json",
            sha256: "bf1c507dc8724ca9cf9903640dacfb69dae2f00edee4f21ceba106a7392f26dd",
            size: 52666,
        },
        ModelFile {
            name: "openvino_config.json",
            sha256: "9da38e88cec069ad54699d627f1c59d36c36a3dfb54b5e1bb5cfdf5832efaf03",
            size: 622,
        },
        ModelFile {
            name: "openvino_decoder_model.bin",
            sha256: "c064991cbafc4381567d29972b7013dc24026de9c326d03eb1e6e4fc44aa959f",
            size: 172534710,
        },
        ModelFile {
            name: "openvino_decoder_model.xml",
            sha256: "aeb09fafbf1c0cbf84baf30f46763436005822faf3b365359b8de0aa04f03047",
            size: 391642,
        },
        ModelFile {
            name: "openvino_detokenizer.bin",
            sha256: "f2b3c47825a1089525ff65c0c8e49271e1dee69a401a04fc827ac2de5b7766e4",
            size: 736198,
        },
        ModelFile {
            name: "openvino_detokenizer.xml",
            sha256: "6e106a14f14b0771b46b7948a99b1d819ff93b2455b7da8f47761ab9dba9dc56",
            size: 9779,
        },
        ModelFile {
            name: "openvino_encoder_model.bin",
            sha256: "0590a8f35f96d57801c55990028d917821ac721026e34b7f3f59d7561fc908e6",
            size: 645332592,
        },
        ModelFile {
            name: "openvino_encoder_model.xml",
            sha256: "60713d4ed3a8ac8ee020e11c4737ec276d14cabc6a082537bddf2c00ba6ce070",
            size: 1518660,
        },
        ModelFile {
            name: "openvino_tokenizer.bin",
            sha256: "adfa3d9a2920d0f314121270a960ab331ec0f05838544bb8ecaaa422282a6fd4",
            size: 1898973,
        },
        ModelFile {
            name: "openvino_tokenizer.xml",
            sha256: "cba304e7bad54773b9d2cbccfbc8501117ecf2e3c0f4f5331742a0a3c9feed93",
            size: 27091,
        },
        ModelFile {
            name: "preprocessor_config.json",
            sha256: "654cf18d3e163b948ceaf9766da56ce0b52de265d58673cf61c9376f126bd499",
            size: 357,
        },
        ModelFile {
            name: "special_tokens_map.json",
            sha256: "baea4ea09372eb4fca86b4e4346139fd73cb807d5087e9de0948e971739c3e74",
            size: 2186,
        },
        ModelFile {
            name: "tokenizer.json",
            sha256: "5c1bf30c9e716e1477bedef846b01be0013daecb89e9e3ef7ab89b23c178df1b",
            size: 3930645,
        },
        ModelFile {
            name: "tokenizer_config.json",
            sha256: "3c75940dfce3a294fca7041a5faff011677f1b68fa85e47511bb8cf6dccaded6",
            size: 282873,
        },
        ModelFile {
            name: "vocab.json",
            sha256: "6788c80b082e9b0d1393147d3a3e62ba19285ac0c82ace8e5ef00f37ead58971",
            size: 835528,
        },
    ],
};
