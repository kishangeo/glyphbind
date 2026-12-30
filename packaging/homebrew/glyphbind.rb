# Homebrew cask for Glyphbind. Use it from a tap (github.com/kishangeo/homebrew-tap,
# Casks/glyphbind.rb): `brew install --cask kishangeo/tap/glyphbind`.
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
cask "glyphbind" do
  version "0.7.0"
  sha256 "6915d4e415b78e517d6bb5f37fb032d9e6a6d53c2816190a7d1482c962e4c014"

  url "https://github.com/kishangeo/glyphbind/releases/download/v#{version}/Glyphbind-macos-universal.dmg"
  name "Glyphbind"
  desc "Offline PDF editor and reader for research documents"
  homepage "https://glyphbind.vercel.app/"

  app "Glyphbind.app"
  binary "#{appdir}/Glyphbind.app/Contents/Resources/bin/glyphbind"

  zap trash: "~/Library/Application Support/Glyphbind"
end
