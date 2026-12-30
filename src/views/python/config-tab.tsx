import { useState } from "react";
import { ConfigEditor } from "@/components/config-editor";
import { Button } from "@/components/ui/button";
import { commands } from "@/lib/bindings";
import { keys } from "@/lib/queries";

const FILES = [
  {
    name: "pip.ini",
    hint: "pip settings: index-url (mirror), trusted-host, proxy",
    placeholder: "[global]\nindex-url = https://pypi.org/simple\ntimeout = 60",
  },
  {
    name: "uv.toml",
    hint: "uv settings: index, cache, Python preferences",
    placeholder: '[[index]]\nurl = "https://pypi.org/simple"\ndefault = true',
  },
];

/** User-level Python settings: pip.ini and uv.toml. */
export function ConfigTab() {
  const [file, setFile] = useState(FILES[0]);
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <div className="flex shrink-0 items-center gap-2">
        {FILES.map((f) => (
          <Button
            key={f.name}
            size="xs"
            variant={file.name === f.name ? "default" : "secondary"}
            onClick={() => setFile(f)}
            className="font-mono"
          >
            {f.name}
          </Button>
        ))}
        <span className="text-xs text-muted-foreground">{file.hint}</span>
      </div>
      <ConfigEditor
        key={file.name}
        queryKey={[...keys.pythonConfig, file.name]}
        load={() => commands.pythonReadConfig(file.name)}
        save={(text) => commands.pythonWriteConfig(file.name, text)}
        placeholder={file.placeholder}
        savedMessage={`${file.name} saved`}
      />
    </div>
  );
}
