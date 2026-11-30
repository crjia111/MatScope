# MatterSim 1M

The pinned mattersim-v1.0.0-1M.pth SHA-256 is 28b0b0b0f13efefee06b47ea4c9105a26bd3e2c8396da193430da96b3b49a8be. See the upstream [model card](https://github.com/microsoft/mattersim/blob/e59b088ee621cafe0df1b399a27299f3e9092ede/MODEL_CARD.md) and [MIT license](https://github.com/microsoft/mattersim/blob/e59b088ee621cafe0df1b399a27299f3e9092ede/LICENSE.txt).

MatterSim 1.2.2 contains a C extension. Platforms building from source need a compatible local compiler; the source skill includes the pinned Windows x64 Zig/Cython build helper. CUDA requires compatible PyTorch and GPU drivers. Prepare these dependencies in the workspace .venv through an approved installation action. The runtime only probes them and validates the local checkpoint.

scripts/setup_models.py validates the existing local file and does not download it. A model prediction is not DFT; record applicability limits and the actual potential used.
