class Lampas < Formula
  desc "Frame-capture graphics debugging for AI agents"
  homepage "https://github.com/formetaohy/Lampas"
  url "https://github.com/formetaohy/Lampas/releases/download/v{{VERSION}}/lampas-{{VERSION}}-macos-arm64.tar.gz"
  sha256 "{{SHA256}}"
  license "MIT"
  version "{{VERSION}}"

  def install
    libexec.install "lampas", "liblampas_capture.dylib", "liblampas_direct3d.dylib"
    bin.write_exec_script libexec/"lampas"
  end

  test do
    system "#{bin}/lampas", "help"
  end
end
