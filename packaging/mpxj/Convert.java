import org.mpxj.ProjectFile;
import org.mpxj.mspdi.MSPDIWriter;
import org.mpxj.reader.UniversalProjectReader;

/** Reads a project file of another program (.mpp first of all) and writes it as MS Project XML. */
public class Convert {
    public static void main(String[] args) throws Exception {
        if (args.length != 2) {
            System.err.println("usage: Convert <in> <out.xml>");
            System.exit(2);
        }
        ProjectFile project = new UniversalProjectReader().read(args[0]);
        if (project == null) {
            System.err.println("not a project file this can read");
            System.exit(1);
        }
        new MSPDIWriter().write(project, args[1]);
    }
}
