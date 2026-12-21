# Import samples

What other password managers and browsers export, for `crates/core/tests/import.rs`. Every
credential in them is made up.

- `chrome.csv`, `firefox.csv`, `safari.csv`: browser password exports; Safari's has an
  `OTPAuth` column.
- `bitwarden.json`, `bitwarden.csv`: Bitwarden's unencrypted exports.
- `1password.csv`: 1Password 8's CSV export.
- `1password.1pux`: 1Password's 1PUX export, a zip of `export.attributes` and `export.data`;
  `1password-export.data.json` is its `export.data`. To remake it after changing that file:

  ```sh
  cp 1password-export.data.json export.data
  echo '{"version":3,"description":"1Password Unencrypted Export","createdAt":1700000200}' > export.attributes
  python3 -c "import zipfile; z = zipfile.ZipFile('1password.1pux', 'w', zipfile.ZIP_DEFLATED); z.write('export.attributes'); z.write('export.data'); z.close()"
  rm export.data export.attributes
  ```
- `keepass.xml`: KeePass 2's XML export, with a Recycle Bin and an Entry's history, which aren't
  imported, and an expiry time, colour and icons, which are (a custom icon as its standard one).
