# Origin of `tests/gnu_sed_testsuite`

The files in `tests/gnu_sed_testsuite/` are the official GNU sed 4.10 testsuite (testsuite/*.sh, plus init.cfg)
from GNU sed 4.10, copied from the official tarball and not
modified.

- Upstream package: GNU sed
- Version: 4.10
- Released: 21 April 2026
- Official download directory: <https://ftp.gnu.org/gnu/sed/>
- Tarball: <https://ftp.gnu.org/gnu/sed/sed-4.10.tar.xz>
- SHA-256: `b8e72182b2ec96a3574e2998c47b7aaa64cc20ce000d8e9ac313cc07cecf28c7`
- License of the imported tests: GNU GPL version 3, same as the upstream
  package (see the upstream COPYING in the tarball).

The SHA-256 was computed from the official tarball downloaded from
ftp.gnu.org. `tests/run_gnu_testsuite.sh` runs this suite against this
project's `sed` binary. It does not modify the imported files.

75 shell tests in testsuite/, driven by testsuite/local.mk. gnulib-tests/ is not imported (library unit tests, not sed behavior).
