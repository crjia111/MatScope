# AI4Kappa models

The assets come from the [pinned AI4Kappa source](https://github.com/Jack-Liu0227/AI4Kappa/tree/de1608c9cae3c934d43324cd01904ffd7e546142). The local runtime checks:

- Bulk modulus (GPa)-pre-trained.pth.tar: bfc8eb09e819ec307a0420b3b37bae64cac657474ba04a219126adda80a33ea7
- Shear modulus (GPa)-pre-trained.pth.tar: 3a7366e13cc1640d6f06078dd45b5eea14a41c3b081726a1ae09a08734acb83b
- atom_init.json: cb90bd2257dbf8cfc4e6b2b6d4348d4616e8e9680f1339b1461137032e0f1894

The module uses the matching [MIT CGCNN architecture](https://github.com/txie-93/cgcnn/blob/f42ab233c4ee0c416879d6bc2d22a264418413ad/cgcnn/model.py) and the upstream 300 K expressions. The setup helper can fetch upstream files for source development, but the scientific host does not execute asset installation; it requires the existing pinned bundle. Dependencies are installed in the workspace .venv through approval.

Kappa-P and Kappa-MTP are separate estimates from predicted moduli and formulas. They are not a full temperature-dependent phonon/BTE transport calculation, nor experimental total conductivity.
