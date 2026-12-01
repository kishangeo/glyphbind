# Homebrew cask for Glyphbind. Use it from a tap (github.com/kishangeo/homebrew-tap,
# Casks/glyphbind.rb): `brew install --cask kishangeo/tap/glyphbind`.
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
cask "glyphbind" do
  version "0.1.3"
  sha256 "12aae898d5d809f0174dd5177ce8d35f68e219c7185eb01492228de389673fe7"

  url "https://github.com/kishangeo/glyphbind/releases/download/v#{version}/Glyphbind-macos-universal.dmg"
  name "Glyphbind"
  desc "Offline PDF editor and reader for research documents"
  homepage "https://glyphbind.vercel.app/"

  app "Glyphbind.app"
  binary "#{appdir}/Glyphbind.app/Contents/Resources/bin/glyphbind"

  zap trash: "~/Library/Application Support/Glyphbind"
end
