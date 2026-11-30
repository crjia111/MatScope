# CrystaLLM checkpoint

The bundled CrystaLLM v1 Small ckpt.pt comes from [Zenodo](https://doi.org/10.5281/zenodo.10642388), under CC BY 4.0. Cite [Antunes, Butler and Grau-Crespo (2024)](https://doi.org/10.1038/s41467-024-54639-7). Its SHA-256 is eeaa5ccb6597da856dfd5007bccea83d40f3bfad10c8837931307fd70a9a0163.

The skill retains the upstream [MIT implementation](https://github.com/lantunes/CrystaLLM/tree/8e81a86f9e064f219f09312f29ecbfc867211784/crystallm) for the model, tokenizer and CIF helpers, with local imports and pymatgen compatibility adjustments. Sampling uses temperature 0.8 and records the effective seed and top-k. Generated novelty and physical feasibility require separate evidence.

scripts/setup_models.py checks the existing local asset; it does not download or unpack a model. The scientific host uses the deployed pinned asset and does not run model installation operations.
